use super::*;
use gml_types::ParsedCall;
use gml_world::bestiary::{starter_pack, BestiaryCatalog};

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
    world
        .narrative_action("resolve", "duel", &exchange, 3)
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
    template.facts = vec!["The GM knows the herd belongs to the sleeping queen.".into()];
    call(&spy, json!({"op":"publish","creatures":[template]}));
    let (_,response)=post(&state,"/world-architect/chat",json!({
        "ruleset_id":"fate_condensed_v1","message":"Author a deer for this island",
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
    call(&spy, json!({"op":"search","query":{"biome":"forest"}}));
    let (_,response)=post(&state,"/story-architect/chat",json!({
        "ruleset_id":"fate_condensed_v1","world_id":world_id,"message":"Find the local creatures",
        "draft":{"title":"The herd","story_brief":"Find the ford","player_character":{"name":"Scout","aspects":["Ferry scout"]}}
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
            "ruleset_id":"fate_condensed_v1","story_id":story["story_id"],"activate":true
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
    let create_check = |opponent: &str| json!({"request_id":"hesitate","action":"overcome","actor":"player","skill":"Notice","intent":"Listen for the animal","opponent":opponent});
    assert!(world
        .fate_action(false, "open", &create_check("fawn"))
        .is_err());
    assert!(world
        .fate_action(false, "open", &create_check("doe"))
        .is_ok());
    world.world_canon.player_place_id = "other_location".into();
    assert!(world.local_creatures(false).is_empty());
    assert!(world
        .change_creatures(&json!([{"id":"doe","condition":"acted offscreen"}]))
        .is_err());
    call(
        &spy,
        json!({"op":"update","changes":[{"id":"doe","condition":"startled"},{"id":"fawn","visible":true}]}),
    );
    let (_, result) = post_turn_request(&state, "Stay back", Some("observe-deer")).await;
    assert_successful_done(&result);
    let (_, body) = get(&state, "/state").await;
    let public = serde_json::from_slice::<Value>(&body).unwrap();
    assert_eq!(public["scene"]["creatures"].as_array().unwrap().len(), 2);
    assert_eq!(public["scene"]["creatures"][0]["condition"], "startled");
    let messages = spy.lock().unwrap().messages.last().unwrap().to_string();
    assert!(messages.contains("CURRENT ENCOUNTER") && messages.contains("silver_deer"));
}
