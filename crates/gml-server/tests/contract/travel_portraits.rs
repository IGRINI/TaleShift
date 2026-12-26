use super::*;
use gml_persistence::DialogRuntime;
use gml_types::{ContentLocale, ParsedCall};
use gml_world::{canon::Place, World, WorldSpec};

fn call(name: &str, args: Value, id: &str) -> ParsedCall {
    ParsedCall::new(name, args.as_object().unwrap().clone(), id)
}

fn relocate(destination: &str) -> ParsedCall {
    call(
        "relocate_player",
        json!({"destination_place_id": destination, "elapsed_minutes": 5, "reason": "The ferry arrives."}),
        destination,
    )
}

async fn turn(state: &AppState, text: &str, request: &str) {
    let (_, events) = post_turn_request(state, text, Some(request)).await;
    assert_successful_done(&events);
}

async fn settled(state: &AppState, chat: &str) -> DialogRuntime {
    timeout(Duration::from_secs(10), async {
        loop {
            let rt = state.store.load_chat("shared", chat).unwrap();
            if rt.visual_assets.pending.is_empty() {
                return rt;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("portrait queue should drain")
}

#[tokio::test]
async fn travel_redraws_the_hero_and_each_moving_companion_on_the_destination_art() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_redraw_min_turns":50, "image_debug":true}).as_object());
    get(&state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    let mut world = World::from_worldgen_for_locale(&WorldSpec::default(), ContentLocale::English);
    world.player_character.name = "Iris".into();
    world.npcs.clear();
    world.world_canon.actors.clear();
    world.refresh_scene_from_canon();
    let origin = world.scene.location_id.clone();
    world.world_canon.insert_place(Place {
        place_id: "harbor".into(),
        name: "Glass Harbor".into(),
        default_description: "Copper cranes overlook the water.".into(),
        ..Default::default()
    });
    for (id, coat) in [("scout", "blue"), ("guide", "green"), ("keeper", "brown")] {
        let npc = json!({"npc_id":id, "name":id, "persona":"", "voice":"", "goals":"",
            "knowledge":"", "secret":"", "current_appearance":format!("A {coat} coat")});
        world
            .npcs
            .insert(id.into(), serde_json::from_value(npc).unwrap());
        world
            .set_npc_presence(id, true, "", true, true, "", "")
            .unwrap();
    }
    world.activate_narrative(&json!({
        "player_character":{"name":"Iris"},
        "npcs":[{"id":"guide","name":"guide"},{"id":"scout","name":"scout"},{"id":"keeper","name":"keeper"}]
    })).unwrap();
    rt.session.world = world;
    state.store.save_owned(rt).unwrap();

    turn(&state, "Wait for the ferry.", "origin").await;
    let mut rt = settled(&state, &chat).await;
    let before = rt.visual_assets.characters.clone();
    for portrait in rt.visual_assets.characters.values_mut() {
        assert!(portrait.has_scene_portrait());
        assert_eq!(portrait.portrait_location.as_deref(), Some(origin.as_str()));
        portrait.portrait_location = None;
    }
    state.store.save_owned(rt).unwrap();
    images.artist.requests.lock().unwrap().clear();
    images.artist.gm_calls.lock().unwrap().extend([
        relocate("harbor"),
        call(
            "move_npc",
            json!({"npc_id":"guide","present":true}),
            "guide-follows",
        ),
        call(
            "move_npc",
            json!({"npc_id":"scout","present":true}),
            "scout-follows",
        ),
    ]);
    turn(
        &state,
        "Take the ferry with the guide and the scout.",
        "arrival",
    )
    .await;
    let arrived = settled(&state, &chat).await;
    assert!(arrived.visual_assets.locations.contains_key("harbor"));
    let portraits = &arrived.visual_assets.characters;
    for id in ["player", "guide", "scout"] {
        let portrait = &portraits[id];
        assert_eq!(
            portrait.portrait_location.as_deref(),
            Some("harbor"),
            "{id}"
        );
        assert_ne!(portrait.url, before[id].url);
        assert_eq!(portrait.base, before[id].base);
    }
    assert_eq!(portraits["keeper"], before["keeper"]);
    let public = image_log(&state, "/state").await;
    assert_eq!(
        public["player_character"]["portrait_url"],
        portraits["player"].url
    );
    let briefs: Vec<Value> = images
        .artist
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter_map(|messages| {
            let user = messages
                .as_array()?
                .iter()
                .find(|msg| msg["role"] == "user")?;
            serde_json::from_str(user["content"].as_str()?).ok()
        })
        .filter(|brief: &Value| {
            brief["shot"]
                .as_str()
                .is_some_and(|s| s.contains("location shown in image 3"))
        })
        .collect();
    assert_eq!(briefs.len(), 3, "{:?}", images.prompts.lock().unwrap());
    assert!(briefs.iter().all(|brief| brief["source"]["surroundings"]
        .as_str()
        .unwrap()
        .contains("Glass Harbor, Copper cranes")));
    assert_eq!(images.last_references.lock().unwrap().len(), 3);

    let (started, waiting) = tokio::sync::oneshot::channel();
    let (release, gate) = tokio::sync::oneshot::channel();
    *images.artist.hold_write.lock().unwrap() = Some((started, gate));
    images
        .artist
        .gm_calls
        .lock()
        .unwrap()
        .push_back(relocate(&origin));
    turn(&state, "Take the ferry back alone.", "return").await;
    timeout(Duration::from_secs(8), waiting)
        .await
        .unwrap()
        .unwrap();
    let returning = state.store.load_chat("shared", &chat).unwrap();
    assert_eq!(returning.visual_assets.pending.len(), 1);
    assert!(returning
        .visual_assets
        .pending
        .contains_key("character/player"));

    images
        .artist
        .gm_calls
        .lock()
        .unwrap()
        .push_back(relocate("harbor"));
    turn(&state, "Return to my companions.", "rejoin").await;
    release.send(()).unwrap();
    timeout(Duration::from_secs(8), async {
        loop {
            let log = image_log(&state, "/images/debug").await;
            if log["entries"][0]["status"] == "ok" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let stayed = settled(&state, &chat).await;
    assert_eq!(stayed.visual_assets.characters, *portraits);
    let count = images.prompts.lock().unwrap().len();
    turn(&state, "Look around the harbor.", "stay").await;
    assert_eq!(
        settled(&state, &chat).await.visual_assets.characters,
        *portraits
    );
    assert_eq!(images.prompts.lock().unwrap().len(), count);
}
