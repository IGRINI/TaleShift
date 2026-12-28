use super::*;
use gml_types::ParsedCall;
use gml_world::bestiary::{starter_pack, BestiaryCatalog};

pub(super) async fn hunting_campaign(state: &AppState) -> String {
    let hero = create_character_via_api(
        state,
        "Scout",
        json!({"player_character":{"name":"Scout","abilities":{"str":30},"skills":{"push":10}}}),
    )
    .await;
    let (status, response) = post(
        state,
        "/chats",
        json!({"story_id":"narrative-ferry","character_id":hero,"activate":true}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&response)
    );
    serde_json::from_slice::<Value>(&response).unwrap()["chat"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

pub(super) fn take_out(state: &AppState, chat: &str, ids: &[&str]) {
    let mut rt = state.store.load_chat("shared", chat).unwrap();
    for id in ids {
        let check = json!({
            "intent":"Defeat the doe","approach":"Cast a net","ability":"str","skill":"push",
            "opponent":id,"opposition_ability":"str",
            "stakes":{"success":[{"subject":id,"key":"condition.taken_out","text":"Defeated"}]}
        });
        let decision = rt
            .session
            .world
            .narrative_action(
                "resolve",
                &format!("net-{id}"),
                &check,
                rt.session.turn.try_into().unwrap(),
            )
            .unwrap();
        assert_eq!(decision["outcome"], "success");
    }
    state.store.save_owned(rt).unwrap();
}

fn call(spy: &Arc<std::sync::Mutex<IdentitySpyState>>, args: Value) {
    spy.lock()
        .unwrap()
        .scripted_calls
        .push_back(ParsedCall::new(
            "bestiary",
            args.as_object().unwrap().clone(),
            "bestiary-test",
        ));
}

#[tokio::test]
async fn defeated_enemy_leaves_world_granted_loot_in_the_playable_scene_once() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let chat = hunting_campaign(&state).await;
    let law = "Every slain creature leaves a mana crystal matching its strength.";
    let mut runtime = state.store.load_chat("shared", &chat).unwrap();
    runtime
        .session
        .world
        .world_canon
        .world_lore
        .world_laws
        .push(law.into());
    state.store.save_owned(runtime).unwrap();
    call(
        &spy,
        json!({"op":"spawn","instances":[{"id":"doe","template_id":"deer"}]}),
    );
    let (_, spawn) = post_turn_request(&state, "Approach the deer", Some("approach")).await;
    assert_successful_done(&spawn);
    take_out(&state, &chat, &["doe"]);
    let defeat = json!({"op":"defeat","id":"doe","loot":{"world_drop":{
        "rule":law,"chance_percent":100,"replaces_species":true,
        "items":[{"name":"Mana crystal","details":"Its light matches the animal's strength."}]}}});
    for request in ["defeat", "retry_defeat"] {
        call(&spy, defeat.clone());
        let (_, stream) = post_turn_request(&state, "Inspect the remains", Some(request)).await;
        assert_successful_done(&stream);
        let runtime = state.store.load_chat("shared", &chat).unwrap();
        let scene = &runtime.session.world.scene;
        assert_eq!(
            scene
                .items
                .iter()
                .filter(|item| item.name == "Mana crystal")
                .count(),
            1
        );
        assert!(runtime.session.world.present_creature("doe").is_none());
    }
}

#[tokio::test]
async fn targeted_skinning_survives_an_empty_plan_and_never_rerolls_the_defeat() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let chat = hunting_campaign(&state).await;
    let (status, _) = post(&state, "/settings", json!({"loot_enabled":true})).await;
    assert_eq!(status, StatusCode::OK);
    let name = starter_pack().creatures.remove(0).name;
    spy.lock().unwrap().loot_reply = Some(
        json!({"options":[{
            "material":"horn","name":"Antlers","details":"One pair","quantity":2,"evidence":name
        }]})
        .as_object()
        .unwrap()
        .clone(),
    );
    call(
        &spy,
        json!({"op":"spawn","instances":[{"id":"stag","template_id":"deer"}]}),
    );
    let (_, spawn) = post_turn_request(&state, "Approach the stag", Some("approach")).await;
    assert_successful_done(&spawn);
    take_out(&state, &chat, &["stag"]);
    call(
        &spy,
        json!({"op":"defeat","id":"stag","lost_materials":["horn"]}),
    );
    let (_, defeat) = post_turn_request(&state, "The antlers broke", Some("defeat")).await;
    assert_successful_done(&defeat);
    let world = state
        .store
        .load_chat("shared", &chat)
        .unwrap()
        .session
        .world;
    let remains = world.inspect_remains("stag").unwrap();
    assert_eq!(remains["loot"]["items"], json!([]));
    assert_eq!(remains["remains"]["lost_materials"], json!(["horn"]));
    assert!(world
        .local_creatures(true)
        .iter()
        .all(|c| c["id"] != "stag"));
    let harvest = json!({"op":"harvest","id":"stag","parts":[
        {"name":"Deer hide","material":"hide","details":"One intact hide."}
    ]});
    call(&spy, json!({"op":"encounter","id":"stag"}));
    call(&spy, harvest.clone());
    spy.lock()
        .unwrap()
        .scripted_calls
        .push_back(ParsedCall::new(
            "take_item",
            json!({"item_id":"harvest_stag_hide"})
                .as_object()
                .unwrap()
                .clone(),
            "pack",
        ));
    let (_, skin) =
        post_turn_request(&state, "Skin the stag and pack the hide", Some("skin")).await;
    assert_successful_done(&skin);
    call(&spy, harvest);
    let (_, repeat) = post_turn_request(&state, "Check the body again", Some("repeat")).await;
    assert_successful_done(&repeat);
    let world = state
        .store
        .load_chat("shared", &chat)
        .unwrap()
        .session
        .world;
    assert_eq!(world.economy.items.len(), 1);
    assert_eq!(world.goods_view()[0]["source"]["creature_id"], "stag");
    assert_eq!(world.goods_view()[0]["spec"]["material"], "hide");
    assert_eq!(
        world.inspect_remains("stag").unwrap()["loot"],
        remains["loot"]
    );
    let data = spy.lock().unwrap();
    assert_eq!(data.loot_requests.len(), 1);
    assert!(data
        .tools
        .iter()
        .any(|tools| tools.to_string().contains("harvest")));
    assert!(data
        .messages
        .last()
        .unwrap()
        .to_string()
        .contains("harvest_stag_hide"));
}

#[tokio::test]
async fn encounter_art_is_immutable_replayable_and_available_only_after_observation() {
    use sha2::{Digest, Sha256};

    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let mut deer = starter_pack().creatures.remove(0);
    let original = "data:image/png;base64,iVBORw0KGgoB";
    let hidden = "data:image/png;base64,iVBORw0KGgoC";
    let art_url = |bytes: &[u8]| format!("/encounter-art/{:x}", Sha256::digest(bytes));
    let original_bytes = b"\x89PNG\r\n\x1a\n\x01";
    let hidden_bytes = b"\x89PNG\r\n\x1a\n\x02";
    let url = art_url(original_bytes);
    let hidden_url = art_url(hidden_bytes);
    for (id, uri) in [("art_deer", original), ("secret_bird", hidden)] {
        deer.id = id.into();
        deer.image = uri.into();
        assert_eq!(
            post(&state, "/bestiary/import", json!({"creature":deer}))
                .await
                .0,
            StatusCode::OK
        );
    }
    let (_, response) = post(
        &state,
        "/chats",
        json!({"ruleset_id":"narrative_v1","story_id":"narrative-ferry","activate":true}),
    )
    .await;
    let chat = serde_json::from_slice::<Value>(&response).unwrap()["chat"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(get(&state, &url).await.0, StatusCode::NOT_FOUND);
    call(
        &spy,
        json!({"op":"spawn","instances":[{"id":"first","template_id":"art_deer"},{"id":"second","template_id":"art_deer"},{"id":"bird","template_id":"secret_bird","visible":false}]}),
    );
    let (_, stream) = post_turn_request(&state, "Watch the herd", Some("painted-herd")).await;
    assert_successful_done(&stream);
    assert!(!stream.contains("data:image/"));
    let (_, body) = get(&state, "/state").await;
    assert!(!String::from_utf8_lossy(&body).contains("data:image/"));
    let public = serde_json::from_slice::<Value>(&body).unwrap();
    let creatures = public["scene"]["creatures"].as_array().unwrap();
    assert!(!creatures.iter().any(|row| row["id"] == "bird"));
    for id in ["first", "second"] {
        let row = creatures.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row["image"], url);
    }
    assert_eq!(
        get(&state, &url).await,
        (StatusCode::OK, original_bytes.to_vec())
    );
    assert_eq!(get(&state, &hidden_url).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        get(&state, "/encounter-art/secret_bird").await.0,
        StatusCode::NOT_FOUND
    );
    assert!(state
        .store
        .observed_encounter_image("other_guest", &url["/encounter-art/".len()..])
        .unwrap()
        .is_none());
    assert_eq!(
        post(&state, "/bestiary/art_deer/image", json!({"image":hidden}))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        get(&state, &url).await,
        (StatusCode::OK, original_bytes.to_vec())
    );
    assert_eq!(get(&state, &hidden_url).await.0, StatusCode::NOT_FOUND);
    let (_, replay) = post_turn_request(&state, "Watch the herd", Some("painted-herd")).await;
    assert_eq!(sse_payloads(&replay).last().unwrap()["replayed"], true);
    assert!(!String::from_utf8_lossy(&get(&state, "/transcript").await.1).contains("data:image/"));
    assert!(!spy
        .lock()
        .unwrap()
        .messages
        .iter()
        .any(|m| m.to_string().contains("data:image/")));

    let mut old = state.store.load_chat("shared", &chat).unwrap().to_payload();
    old["session"]["world"]["encounter_creatures"]
        .as_object_mut()
        .unwrap()
        .remove("art_version");
    old["transcript"] = json!([{"event":{"kind":"scene_update","data":{"creatures":[
        {"id":"bird","template_id":"secret_bird","image":hidden}]}}}]);
    old["session"]["gm_messages"] =
        json!([{"role":"tool","content":format!("Earlier sighting {hidden}")}]);
    let migrated = state
        .store
        .runtime_from_payload(
            "shared",
            &chat,
            &old.to_string(),
            "Saved".into(),
            "".into(),
            "".into(),
            "".into(),
            0,
        )
        .unwrap();
    assert_eq!(
        migrated.transcript[0]["event"]["data"]["creatures"][0]["image"],
        hidden_url
    );
    assert!(!migrated.session.gm_messages[0]
        .to_string()
        .contains("data:image/"));
    state.store.save_owned(migrated).unwrap();
    assert_eq!(
        get(&state, &hidden_url).await,
        (StatusCode::OK, hidden_bytes.to_vec())
    );
}

#[test]
fn encounter_instances_cannot_shadow_places_regions_or_routes() {
    let tmp = tempfile::tempdir().unwrap();
    let server = mock_state(&tmp);
    let mut world = gml_world::World::from_worldgen_with_dice_seed(
        &gml_world::WorldSpec::from_seed("1234"),
        1234,
    );
    let names = vec![
        world.encounter_place_id().to_owned(),
        world.world_canon.regions.keys().next().unwrap().clone(),
        world.world_canon.transitions.keys().next().unwrap().clone(),
    ];
    for id in names {
        assert!(world
            .spawn_creatures(
                &json!([{"id":id,"template_id":"deer"}]),
                server.store.as_ref()
            )
            .is_err());
    }
    assert!(world.creatures.is_empty());
}

#[test]
fn narrative_withdrawal_and_defeat_respect_the_actual_exchange() {
    let tmp = tempfile::tempdir().unwrap();
    let server = mock_state(&tmp);
    let mut world =
        gml_world::World::empty_with_rng(gml_world::MersenneTwister::from_u128_seed(12));
    world.scene.location_id = "ford".into();
    world.activate_narrative(&json!({"player_character":{"name":"Pilot","abilities":{"str":30},"skills":{"push":10}}})).unwrap();
    world
        .spawn_creatures(
            &json!([{"id":"doe","template_id":"deer"},{"id":"wyrm","template_id":"dragon"}]),
            server.store.as_ref(),
        )
        .unwrap();

    for patch in [
        json!({"active":false}),
        json!({"condition":"defeated"}),
        json!({"visible":false}),
        json!({"transition":"withdraw"}),
        json!({"transition":"hide"}),
        json!({"transition":"taken_out"}),
    ] {
        let mut change = patch;
        change["id"] = json!("wyrm");
        assert!(world.change_creatures(&json!([change])).is_err());
        assert!(world.present_creature("wyrm").unwrap().visible);
    }
    let update = |id: &str, transition: &str| json!([{"id":id,"transition":transition}]);
    world.change_creatures(&update("doe", "withdraw")).unwrap();
    assert!(world.present_creature("doe").is_none());
    world.change_creatures(&update("doe", "return")).unwrap();

    let fact = json!({"subject":"wyrm","key":"condition.withdrawal","text":"Falls back from the bank","readers":["public"]});
    world
        .narrative_action(
            "record_fact",
            "unopposed",
            &json!({"fact":fact,"reason":"The fog is thick"}),
            0,
        )
        .unwrap();
    assert!(world.change_creatures(&update("wyrm", "withdraw")).is_err());
    let mut exchange = json!({"intent":"Push the dragon away from the pier","approach":"Pull the mooring rope","ability":"str","skill":"push",
        "opponent":"wyrm","opposition_ability":"str","stakes":{"success":[fact]}});
    let decision = world
        .narrative_action("resolve", "retreat", &exchange, 1)
        .unwrap();
    assert_eq!(decision["outcome"], "success");
    world.change_creatures(&update("wyrm", "withdraw")).unwrap();
    assert!(world.present_creature("wyrm").is_none());
    assert!(world.change_creatures(&update("wyrm", "return")).is_err());
    world.narrative_action("close_fact","return",&json!({"subject":"wyrm","key":"condition.withdrawal","reason":"Comes back after the pier settles"}),2).unwrap();
    world.change_creatures(&update("wyrm", "return")).unwrap();
    exchange["stakes"]["success"][0] = json!({"subject":"wyrm","key":"taken_out","text":"Surrenders and leaves the duel","readers":["public"]});
    exchange["exchange"] = json!("attack");
    assert!(world
        .narrative_action("resolve", "duel", &exchange, 3)
        .is_err());
    let response = json!({
        "exchange":"defend","effect":"physical","actor":"wyrm","opponent":"player",
        "intent":"Knock the pilot overboard","approach":"Sweep the bank with a wing",
        "ability":"str","opposition_ability":"str","opposition_skill":"push",
        "stakes":{"success":[{"subject":"player","key":"condition.overboard","text":"In the water","readers":["player"]}]}
    });
    let defense = world
        .narrative_action("resolve", "wing", &response, 3)
        .unwrap();
    assert_eq!(defense["outcome"], "failure");
    assert_eq!(defense["exchange"]["can_finish"], true);
    world
        .narrative_action("resolve", "duel", &exchange, 4)
        .unwrap();
    world
        .change_creatures(&update("wyrm", "taken_out"))
        .unwrap();
    assert!(world.change_creatures(&update("wyrm", "return")).is_err());
}

#[tokio::test]
async fn architect_and_gm_share_scoped_templates_and_creatures_survive_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let mut template = starter_pack().creatures.remove(0);
    template.id = "silver_deer".into();
    template.size = gml_world::bestiary::CreatureSize::Small;
    template.facts = vec!["The GM knows the herd belongs to the sleeping queen.".into()];
    call(&spy, json!({"op":"publish","creatures":[template]}));
    let (_,response)=post(&state,"/world-architect/chat",json!({
        "ruleset_id":"narrative_v1","message":"Author a deer for this island",
        "draft":{"title":"Silver Island","world_lore":{"name":"Silver Island","public_premise":"Fog covers the hill."}}
    })).await;
    let world = architect_result(&response);
    let world_id = world["world_id"].as_str().unwrap();
    assert!(
        BestiaryCatalog::get(state.store.as_ref(), Some(world_id), "silver_deer")
            .unwrap()
            .is_some()
    );
    assert!(
        BestiaryCatalog::get(state.store.as_ref(), Some("unrelated"), "silver_deer")
            .unwrap()
            .is_none()
    );
    for architect in [true, false] {
        let query = |size| json!({"op":"search","query":{"q":"silver_deer","size":size}});
        let search = |size| {
            gml_agents::bestiary_tools::catalog_action(
                state.store.as_ref(),
                Some(world_id),
                &query(size),
                architect,
            )
            .unwrap()
        };
        assert_eq!(search("small")["creatures"][0]["size"], "small");
        assert_eq!(search("large")["creatures"], json!([]));
    }
    call(
        &spy,
        json!({"op":"search","query":{"biome":"forest","size":"small"}}),
    );
    let (_,response)=post(&state,"/story-architect/chat",json!({
        "ruleset_id":"narrative_v1","world_id":world_id,"message":"Find the local creatures",
        "draft":{"title":"The herd","story_brief":"Find the ford","player_character":{"name":"Scout","background":"Ferry scout"}}
    })).await;
    let story = architect_result(&response);
    assert!(spy
        .lock()
        .unwrap()
        .messages
        .last()
        .unwrap()
        .to_string()
        .contains("silver_deer"));
    let (status, response) = post(
        &state,
        "/chats",
        json!({
            "ruleset_id":"narrative_v1","story_id":story["story_id"],"activate":true
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&response)
    );
    let chat = serde_json::from_slice::<Value>(&response).unwrap()["chat"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    call(
        &spy,
        json!({"op":"spawn","instances":[{"id":"doe","template_id":"silver_deer"},{"id":"fawn","template_id":"silver_deer","visible":false}]}),
    );
    let (_, first) = post_turn_request(&state, "Step towards the ford", Some("meet-deer")).await;
    assert_successful_done(&first);
    let (_, replayed) = post_turn_request(&state, "Step towards the ford", Some("meet-deer")).await;
    assert_eq!(sse_payloads(&replayed).last().unwrap()["replayed"], true);
    let (_, body) = get(&state, "/state").await;
    let public = serde_json::from_slice::<Value>(&body).unwrap();
    assert_eq!(public["scene"]["creatures"].as_array().unwrap().len(), 1);
    assert_eq!(public["scene"]["creatures"][0]["id"], "doe");
    assert!(!public.to_string().contains("sleeping queen"));
    let mut restored = state.store.load_chat("shared", &chat).unwrap();
    let world = &mut restored.session.world;
    assert_eq!(world.creatures.len(), 2);
    assert!(!world.npcs.contains_key("doe"));
    assert!(!restored.session.npc_clients.contains_key("doe"));
    assert_eq!(
        world.saved_creatures()["templates"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    assert!(world.spawn_creatures(&json!([{"id":"third","template_id":"silver_deer"},{"id":"absent","template_id":"missing"}]),state.store.as_ref()).is_err());
    assert!(!world.creatures.contains_key("third"));
    let check = |opponent: &str| json!({"intent":"Listen for the animal","approach":"Watch its movement","ability":"wis","opponent":opponent,"opposition_ability":"dex"});
    assert!(world
        .narrative_action("resolve", "listen", &check("absent"), 1)
        .is_err());
    assert!(world
        .narrative_action("resolve", "listen", &check("doe"), 1)
        .is_ok());
    world.world_canon.player_place_id = "other_location".into();
    assert!(world.local_creatures(false).is_empty());
    assert!(world
        .change_creatures(&json!([{"id":"doe","condition":"acted offscreen"}]))
        .is_err());
    call(
        &spy,
        json!({"op":"update","changes":[{"id":"fawn","transition":"reveal"}]}),
    );
    let (_, result) = post_turn_request(&state, "Stay back", Some("observe-deer")).await;
    assert_successful_done(&result);
    let (_, body) = get(&state, "/state").await;
    let public = serde_json::from_slice::<Value>(&body).unwrap();
    assert_eq!(public["scene"]["creatures"].as_array().unwrap().len(), 2);
    assert!(public["scene"]["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["id"] == "fawn"));
    assert_eq!(public["scene"]["creatures"][0]["size"], "small");
    let messages = spy.lock().unwrap().messages.last().unwrap().to_string();
    assert!(messages.contains("CURRENT ENCOUNTER") && messages.contains("silver_deer"));
}
