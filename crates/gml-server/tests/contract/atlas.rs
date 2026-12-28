use super::{create_saved_world, create_test_character, get, mock_state, post, post_bytes};
use axum::http::StatusCode;
use serde_json::{json, Value};

fn body(response: (StatusCode, Vec<u8>)) -> Value {
    let (status, data) = response;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&data));
    serde_json::from_slice(&data).unwrap()
}

pub(super) fn architect_layout(state: &super::AppState, id: &str, options: Value) {
    let saved = state.world_store.world_atlas(id).unwrap();
    let plan = saved
        .generation()
        .with_options(options.as_object().unwrap())
        .unwrap();
    state
        .world_store
        .generate_architect_atlas(id, plan, &saved.revision(), false)
        .unwrap();
}

#[tokio::test]
async fn public_deeds_reveal_a_governments_name_without_revealing_hidden_sites() {
    use gml_world::atlas::WorldAtlas;

    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = state.store.get_active("shared").unwrap();
    let mut runtime = state.store.load_chat("shared", &id).unwrap();
    let world = &mut runtime.session.world;
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let town = atlas.sites.iter().find(|s| s.faction_id.is_some()).unwrap().clone();
    let owner = town.faction_id.clone().unwrap();
    world.restore_legacy_atlas(atlas);
    let canon = &mut world.world_canon;
    canon.atlas_place_hexes.insert(canon.player_place_id.clone(), town.hex());
    canon.atlas_discovery = Default::default();
    canon.atlas_discovery.visit_tile(canon.atlas.as_ref().unwrap(), town.hex());
    assert!(world.player_reputation().unwrap()["current_state_id"].is_null());
    world.reputation_action(&json!({
        "op":"deed","event_id":"vigil","public":true,"impact":"service","reason":"Held the watch"
    })).unwrap();
    state.store.save_owned(runtime).unwrap();
    let campaign = body(get(&state, &format!("/chats/{id}/atlas")).await);
    let player = body(get(&state, "/state").await);
    assert_eq!(campaign["reputation"],player["reputation"]);
    assert_eq!(campaign["politics"],player["politics"]);
    assert_eq!(campaign["politics"]["current_state_id"],owner);
    assert_eq!(campaign["estates"],json!([]));
    assert_eq!(campaign["politics"]["estates"],json!([]));
    assert!(!campaign["politics"].to_string().contains(&town.place_id));
    assert_eq!(campaign["reputation"]["current_state_id"],owner);
    assert_eq!(campaign["reputation"]["states"][0]["fame"],10);
    let view = &campaign["atlas"];
    assert!(view["sites"].as_array().unwrap().is_empty());
    assert!(view["factions"].as_array().unwrap().is_empty());
    assert_eq!(view["states"][0]["id"],owner);
    assert!(!view.to_string().contains(&town.place_id));
    for cell in view["states"][0]["hexes"].as_array().unwrap() {
        assert!(view["tiles"].as_array().unwrap().iter()
            .any(|tile|tile["x"] == cell["x"] && tile["y"] == cell["y"]));
    }
}

#[tokio::test]
async fn studio_and_campaign_agree_on_public_houses_without_sharing_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create_saved_world(&state,"Two Rivers").await;
    architect_layout(&state,&id,json!({"seed":42,"factions":[
        {"id":"vale","name":"Kingdom of the Vale"},{"id":"ford","name":"Ford Republic"}
    ]}));
    let path = format!("/worlds/{id}/atlas");
    let studio = body(get(&state,&path).await);
    let entry = &studio["estates"][0];
    assert!(entry["hexes"].as_array().is_some_and(|tiles| !tiles.is_empty()));
    assert_eq!(studio["politics"]["governments"].as_array().unwrap().len(),2);
    let site_id = entry["id"].as_str().unwrap();
    let chat = state.store.get_active("shared").unwrap();
    let mut runtime = state.store.load_chat("shared",&chat).unwrap();
    let world = &mut runtime.session.world;
    world.restore_legacy_atlas(state.world_store.world_atlas(&id).unwrap().map);
    let canon = &mut world.world_canon;
    canon.atlas_discovery=Default::default();
    canon.atlas_discovery.learn_site(canon.atlas.as_ref().unwrap(),site_id);
    world.politics_action(&json!({"op":"charter","request_id":"motto","reason":"New charter",
        "args":{"house_id":entry["house_id"],"motto":"We stand alone"}})).unwrap();
    state.store.save_owned(runtime).unwrap();
    let play = body(get(&state,&format!("/chats/{chat}/atlas")).await);
    assert_eq!(play["estates"].as_array().unwrap().len(),1);
    assert_eq!(play["estates"][0]["id"],entry["id"]);
    assert_eq!(play["estates"][0]["house_id"],entry["house_id"]);
    assert!(play["politics"].to_string().contains("We stand alone"));
    assert_eq!(body(get(&state,&path).await),studio);
}

#[tokio::test]
async fn atlas_reads_the_committed_map_while_a_turn_is_streaming() {
    use super::{assert_successful_done, gated_turn_state, post_turn_request};
    use gml_world::atlas::WorldAtlas;
    use tokio::time::{timeout, Duration};

    let tmp = tempfile::tempdir().unwrap();
    let (state, gate) = gated_turn_state(&tmp);
    let chat = state.store.get_active("shared").unwrap();
    let mut runtime = state.store.load_chat("shared", &chat).unwrap();
    let map = WorldAtlas::generate(42, Default::default()).unwrap();
    let start = map.start_hex();
    let end = map
        .tiles
        .iter()
        .find(|t| t.biome.is_land() && t.hex().distance(start) == 1)
        .unwrap()
        .hex();
    runtime.session.world.restore_legacy_atlas(map);
    state.store.save_owned(runtime).unwrap();
    let path = format!("/chats/{chat}/atlas");
    let preview = format!("{path}/travel?x={}&y={}", end.x, end.y);
    let trip = body(get(&state, &preview).await);
    let command = format!(
        "/atlas {}",
        json!({"origin":trip["trip"]["origin"],"destination":end,"label":"Walk"})
    );
    let other = state.clone();
    let pending = tokio::spawn(async move {
        post_turn_request(&other, &command, Some("atlas-while-streaming")).await
    });
    timeout(Duration::from_secs(3), gate.started.notified())
        .await
        .unwrap();
    let reads = timeout(Duration::from_secs(3), async {
        let current = body(get(&state, &path).await);
        assert_eq!(current["current_hex"], json!(start));
        assert_eq!(body(get(&state, &preview).await), trip);
        assert_eq!(
            get(&state, &format!("{path}/illustration")).await.0,
            StatusCode::NOT_FOUND
        );
    })
    .await;
    gate.release.notify_one();
    reads.expect("atlas reads waited for the pending GM response");
    assert_successful_done(&pending.await.unwrap().1);
    assert_eq!(body(get(&state, &path).await)["current_hex"], json!(end));
}

#[tokio::test]
async fn atlas_teleport_preview_matches_the_confirmed_turn_without_advancing_time() {
    use super::{assert_successful_done, install_identity_spy, post_turn_request, sse_payloads};
    use gml_world::atlas::WorldAtlas;

    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let _spy = install_identity_spy(&mut state);
    let chat = state.store.get_active("shared").unwrap();
    let mut runtime = state.store.load_chat("shared", &chat).unwrap();
    let world = &mut runtime.session.world;
    let map = WorldAtlas::generate(42, Default::default()).unwrap();
    let start = map.start_hex();
    let next = map
        .tiles
        .iter()
        .find(|t| t.biome.is_land() && t.hex().distance(start) == 1)
        .unwrap()
        .hex();
    world.restore_legacy_atlas(map);
    let origin = world.world_canon.player_place_id.clone();
    world.travel_atlas(&origin, next, 1).unwrap();
    world
        .activate_narrative(&json!({"player_character":{"name":"Wren","facts":[
            {"key":"ability.teleport","text":"Can return to known places","readers":["player"]}
        ]}}))
        .unwrap();
    let before = world.world_canon.clock_minutes;
    state.store.save_owned(runtime).unwrap();
    let path = format!("/chats/{chat}/atlas");
    let preview = body(
        get(
            &state,
            &format!("{path}/travel?mode=teleport&x={}&y={}", start.x, start.y),
        )
        .await,
    );
    let trip = &preview["trip"];
    assert_eq!(trip["mode"], "teleport", "{preview}");
    assert_eq!(trip["minutes"], 0);
    let command = format!(
        "/atlas {}",
        json!({"origin":trip["origin"],"destination":start,
        "mode":trip["mode"],"label":"I teleport home"})
    );
    let (_, response) = post_turn_request(&state, &command, Some("teleport-home")).await;
    assert_successful_done(&response);
    assert!(!sse_payloads(&response).iter().any(|e| e["kind"] == "time"));
    let saved = state.store.load_chat("shared", &chat).unwrap();
    assert_eq!(saved.session.world.world_canon.player_place_id, origin);
    assert_eq!(saved.session.world.world_canon.clock_minutes, before);
}

#[tokio::test]
async fn atlas_uses_selected_pace_without_asking_or_switching_to_vehicle() {
    use super::{assert_successful_done, install_identity_spy, sse_payloads};
    use gml_world::atlas::WorldAtlas;

    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let _spy = install_identity_spy(&mut state);
    state
        .settings
        .update(json!({"gm_suggest_options":true}).as_object());
    let chat = state.store.get_active("shared").unwrap();
    let mut runtime = state.store.load_chat("shared", &chat).unwrap();
    let world = &mut runtime.session.world;
    let map = WorldAtlas::generate(42, Default::default()).unwrap();
    let start = map.start_hex();
    let end = map
        .tiles
        .iter()
        .find(|t| t.biome.is_land() && t.hex().distance(start) == 1)
        .unwrap()
        .hex();
    world.restore_legacy_atlas(map);
    world
        .activate_narrative(&json!({"player_character":{"name":"Wren","facts":[
            {"key":"transport.vehicle","text":"Cart","readers":["player"]}
        ]}}))
        .unwrap();
    let before = world.world_canon.clock_minutes;
    let walking = world.plan_atlas_mode(end, "walk").unwrap();
    let running = world.plan_atlas_mode(end, "run").unwrap();
    assert!(running.minutes < walking.minutes);
    state.store.save_owned(runtime).unwrap();
    let path = format!("/chats/{chat}/atlas/travel?x={}&y={}", end.x, end.y);
    assert_eq!(body(get(&state, &path).await)["trip"]["mode"], "walk");
    let preview = body(get(&state, &format!("{path}&mode=run")).await);
    assert_eq!(preview["trip"]["mode"], "run");
    assert_eq!(preview["trip"]["minutes"], running.minutes);
    assert_eq!(body(get(&state, &format!("{path}&mode=wings")).await)["unavailable"], "mode_unavailable");
    let command = format!("/atlas {}", json!({"origin":running.origin,
        "destination":end,"mode":"run","label":"I run there."}));
    let (_, response) = super::post(&state, "/turn", json!({
        "text":command,"movement_mode":"run","request_id":"run"
    })).await;
    let response = String::from_utf8(response).unwrap();
    assert_successful_done(&response);
    let frames = sse_payloads(&response);
    assert_eq!(frames.iter().filter(|e| e["kind"] == "time").count(), 1);
    assert!(!frames.iter().any(|e| e["kind"] == "player_options"));
    let saved = state.store.load_chat("shared", &chat).unwrap();
    let canon = &saved.session.world.world_canon;
    assert_eq!(canon.planned_destination, None);
    assert_eq!(canon.atlas_hex_for_place(&canon.player_place_id), Some(end));
    assert_eq!(canon.clock_minutes, before + running.minutes);
}

#[tokio::test]
async fn atlas_flight_can_correct_ground_calls_in_the_same_turn() {
    use super::{assert_successful_done, install_identity_spy, post_turn_request, sse_payloads};
    use gml_world::atlas::WorldAtlas;

    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let chat = state.store.get_active("shared").unwrap();
    let mut runtime = state.store.load_chat("shared", &chat).unwrap();
    let world = &mut runtime.session.world;
    let map = WorldAtlas::generate(42, Default::default()).unwrap();
    let start = map.start_hex();
    let end = map
        .tiles
        .iter()
        .find(|t| t.biome.is_land() && t.hex().distance(start) == 1)
        .unwrap()
        .hex();
    world.restore_legacy_atlas(map);
    world
        .activate_narrative(&json!({"player_character":{"name":"Wren","facts":[
            {"key":"ability.flight.magic","text":"Wind","readers":["player"]}
        ]},"scene":{"open_sky":true}}))
        .unwrap();
    let origin = world.world_canon.player_place_id.clone();
    world
        .world_canon
        .place_mut(&origin)
        .unwrap()
        .set_open_sky(true);
    for id in ["gate", "market"] {
        let mut place = gml_world::Place {
            place_id: id.into(),
            name: id.into(),
            kind: "square".into(),
            ..Default::default()
        };
        place.mark_visited();
        world.world_canon.insert_place(place);
        world.world_canon.locate_atlas_place(id, end).unwrap();
    }
    world.world_canon.planned_destination = Some(end);
    let before = world.world_canon.clock_minutes;
    let flight = world.plan_atlas_mode(end, "magic").unwrap();
    state.store.save_owned(runtime).unwrap();
    for (name, args, id) in [
        (
            "travel_to",
            json!({"destination_place_id":"market","reason":"Летит прямо на рынок"}),
            "missing_method",
        ),
        (
            "world_atlas",
            json!({"op":"travel","center":end,"mode":"walk"}),
            "wrong_mode",
        ),
        (
            "world_atlas",
            json!({"op":"travel","center":end,"mode":"magic","landing_place_id":"market"}),
            "fly",
        ),
    ] {
        spy.lock()
            .unwrap()
            .scripted_calls
            .push_back(gml_types::ParsedCall::new(
                name,
                args.as_object().unwrap().clone(),
                id,
            ));
    }
    let (_, answer) = post_turn_request(&state, "Полечу", Some("departure")).await;
    assert_successful_done(&answer);
    let frames = sse_payloads(&answer);
    assert_eq!(frames.iter().filter(|e| e["kind"] == "time").count(), 1);
    let saved = state.store.load_chat("shared", &chat).unwrap();
    let canon = &saved.session.world.world_canon;
    assert_eq!(canon.atlas_hex_for_place(&canon.player_place_id), Some(end));
    assert_eq!(canon.clock_minutes, before + flight.minutes);
    assert_eq!(canon.planned_destination, None);
    assert_eq!(canon.player_place_id, "market");
    let path = format!("/chats/{chat}/atlas/travel?mode=magic&x={}&y={}", start.x, start.y);
    let preview = body(get(&state, &path).await);
    let landing = preview["landings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["place_id"] == origin)
        .unwrap();
    let command = format!(
        "/atlas {}",
        json!({"origin":"market","destination":start,
        "mode":landing["mode"],"landing_place_id":origin,"label":"Лечу обратно."})
    );
    let (_, response) = post_turn_request(&state, &command, Some("return")).await;
    assert_successful_done(&response);
    let saved = state.store.load_chat("shared", &chat).unwrap();
    let canon = &saved.session.world.world_canon;
    assert_eq!(canon.player_place_id, origin);
    assert_eq!(
        canon.clock_minutes,
        before + flight.minutes + landing["minutes"].as_i64().unwrap()
    );
}

#[tokio::test]
async fn atlas_travel_preview_and_turn_share_the_route_and_charge_time_once() {
    use super::{assert_successful_done, install_identity_spy, post_turn_request, sse_payloads};
    use gml_world::atlas::WorldAtlas;
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let _spy = install_identity_spy(&mut state);
    let chat = state.store.get_active("shared").unwrap();
    let mut runtime = state.store.load_chat("shared", &chat).unwrap();
    let world = &mut runtime.session.world;
    let map = WorldAtlas::generate(42, Default::default()).unwrap();
    let start = map.start_hex();
    let end = map
        .tiles
        .iter()
        .find(|t| t.biome.is_land() && t.hex().distance(start) == 1)
        .unwrap()
        .hex();
    world.restore_legacy_atlas(map);
    let before = world.world_canon.clock_minutes;
    state.store.save_owned(runtime).unwrap();
    let path = format!("/chats/{chat}/atlas");
    let preview = body(get(&state, &format!("{path}/travel?x={}&y={}", end.x, end.y)).await);
    let trip = &preview["trip"];
    assert_eq!(trip["mode"], "walk", "{preview}");
    let command = format!(
        "/atlas {}",
        json!({"origin":trip["origin"],"destination":end,"label":"Walk to the next hex"})
    );
    let (_, response) = post_turn_request(&state, &command, Some("walk-hex")).await;
    assert_successful_done(&response);
    let frames = sse_payloads(&response);
    assert_eq!(frames.iter().filter(|e| e["kind"] == "time").count(), 1);
    assert!(frames
        .iter()
        .any(|e| e["kind"] == "player" && e["data"] == "Walk to the next hex"));
    assert_eq!(body(get(&state, &path).await)["current_hex"], json!(end));
    let (_, replay) = post_turn_request(&state, &command, Some("walk-hex")).await;
    assert_eq!(sse_payloads(&replay).last().unwrap()["replayed"], true);
    let saved = state.store.load_chat("shared", &chat).unwrap();
    let world = &saved.session.world;
    assert_eq!(
        world.time.absolute_minutes,
        before + trip["minutes"].as_i64().unwrap()
    );
    assert_eq!(
        world.world_canon.atlas_gateway(start),
        trip["origin"].as_str()
    );
    assert_eq!(
        world.world_canon.atlas_gateway(end),
        Some(world.scene.location_id.as_str())
    );
}

#[tokio::test]
async fn authored_continents_survive_partial_saves_rerolls_and_import() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    state
        .settings
        .update(json!({"image_enabled":false}).as_object());
    let region = json!({
        "id":"heartwood", "name":"Heartwood", "center":{"x":50,"y":50},
        "biome_weights":{"forest":9,"wetlands":1}, "faction_id":"canopy_court",
        "visual_style":"Tall living bridges above an oak canopy."
    });
    let created = body(
        post(
            &state,
            "/worlds",
            json!({
                "draft":true, "title":"Heartwood", "atlas_generation":{
                    "regions":[region], "seed":17, "illustrate":false
                }
            }),
        )
        .await,
    );
    let id = created["world"]["id"].as_str().unwrap();
    let url = format!("/worlds/{id}/atlas");
    let original = body(get(&state, &url).await);
    let profiles = original["regions"].clone();
    assert_eq!(profiles[0]["id"], "heartwood");
    assert_eq!(original["settings"]["continents"], 1);
    assert_eq!(original["atlas"]["regions"], profiles);
    assert_eq!(
        body(get(&state, &format!("{url}?summary=true")).await)["regions"],
        profiles
    );
    let preview = body(get(&state, &format!("{url}?fog=true")).await);
    assert!(preview.get("regions").is_none());
    assert!(preview["atlas"].get("regions").is_none());

    body(
        post(
            &state,
            &format!("/worlds/{id}"),
            json!({
                "draft":true, "title":"Heartwood", "world_lore":{"cultures":["Reef builders"]},
                "atlas_generation":{"settings":{"km_per_hex":55}}
            }),
        )
        .await,
    );
    let scaled = body(get(&state, &url).await);
    assert_eq!(scaled["atlas"]["tiles"], original["atlas"]["tiles"]);
    assert_eq!(scaled["atlas"]["sites"], original["atlas"]["sites"]);
    assert_eq!(scaled["regions"], profiles);

    architect_layout(&state, id, json!({"seed":19,"settings":{"width":60}}));
    let rerolled = body(get(&state, &url).await);
    assert_eq!(rerolled["settings"]["km_per_hex"], 55);
    assert_eq!(rerolled["regions"], profiles);
    let (status, package) = get(&state, &format!("/worlds/{id}/export")).await;
    assert_eq!(status, StatusCode::OK);
    body(
        post_bytes(
            &state,
            "/library/import?overwrite=1",
            "application/zip",
            package,
        )
        .await,
    );
    assert_eq!(body(get(&state, &url).await), rerolled);

    for recipe in [
        json!({"seed":99}),
        json!({"settings":{"height":30}}),
        json!({"regions":[],"settings":{"continents":2}}),
    ] {
        let bad = post(&state, &format!("/worlds/{id}"), json!({
            "draft":true, "title":"Heartwood", "atlas_generation":recipe,"base_revision":rerolled["revision"]
        })).await;
        assert_eq!(bad.0, StatusCode::BAD_REQUEST);
        assert_eq!(body(get(&state, &url).await), rerolled);
    }
    architect_layout(
        &state,
        id,
        json!({"regions":[],"settings":{"continents":2}}),
    );
    let cleared = body(get(&state, &url).await);
    assert_eq!(cleared["settings"]["continents"], 2);
    assert_eq!(cleared["regions"], json!([]));
    assert!(cleared["atlas"]["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .all(|tile| tile.get("region_id").is_none()));
}

#[tokio::test]
async fn atlas_names_and_factions_keep_their_original_response_language() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    state
        .settings
        .update(json!({"response_language":"ru", "image_enabled":false}).as_object());
    let created = body(
        post(
            &state,
            "/worlds",
            json!({
                "draft":true, "title":"Переправа", "atlas_generation":{"seed":46,"illustrate":false}
            }),
        )
        .await,
    );
    let id = created["world"]["id"].as_str().unwrap();
    let url = format!("/worlds/{id}/atlas");
    let expected = body(get(&state, &url).await)["factions"].clone();
    assert_eq!(created["world"]["atlas_content_locale"], "ru");
    assert_eq!(expected[0]["name"], "Речная лига");

    state
        .settings
        .update(json!({"response_language":"en"}).as_object());
    let updated = body(post(&state, &format!("/worlds/{id}"), json!({
        "draft":true, "title":"River", "atlas_content_locale":"en", "world_lore":{"name":"River"}
    })).await);
    assert_eq!(updated["world"]["atlas_content_locale"], "ru");
    let before = body(get(&state, &url).await);
    assert!(before["atlas"]["sites"]
        .as_array()
        .unwrap()
        .iter()
        .all(|site| {
            site["name"]
                .as_str()
                .unwrap()
                .chars()
                .all(|c| c == ' ' || ('А'..='я').contains(&c) || c == 'ё')
        }));
    architect_layout(
        &state,
        id,
        json!({"seed":75,"settings":{"width":32,"height":18}}),
    );
    let map = body(get(&state, &url).await);
    for (a, b) in before["atlas"]["sites"]
        .as_array()
        .unwrap()
        .iter()
        .zip(map["atlas"]["sites"].as_array().unwrap())
    {
        assert_eq!(a["name"], b["name"]);
        assert_eq!(a["place_id"], b["place_id"]);
    }
    assert_eq!(map["factions"], expected);
}

#[tokio::test]
async fn atlas_package_and_discoveries_survive_separate_campaigns_and_regeneration() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create_saved_world(&state, "Tidewater").await;
    let path = format!("/worlds/{id}/atlas");
    let initial = body(get(&state, &path).await);
    let all = &initial["atlas"];
    let dungeon = all["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind"] == "dungeon")
        .unwrap();
    let dungeon_id = dungeon["place_id"].as_str().unwrap();
    let known_hex = format!(
        "{path}?fog=true&dungeon_fog=true&preview_x={}&preview_y={}",
        dungeon["x"], dungeon["y"]
    );
    assert!(!body(get(&state, &known_hex).await)
        .to_string()
        .contains(dungeon_id));
    let marked = body(get(&state, &format!("{known_hex}&preview_site={dungeon_id}")).await);
    assert_eq!(marked["atlas"]["sites"][0]["place_id"], dungeon_id);
    assert_eq!(marked["atlas"]["sites"][0]["floors"], Value::Null);

    let character = create_test_character(&state).await;
    let launch =
        json!({"world_id":id, "story_id":"procedural", "character_id":character, "activate":true});
    let chat = body(post(&state, "/chats", launch.clone()).await);
    let chat_path = format!("/chats/{}/atlas", chat["active_chat_id"].as_str().unwrap());
    let player = body(get(&state, &chat_path).await);
    assert!(player.get("settings").is_none() && player.get("seed").is_none());
    assert!(!player.to_string().contains(dungeon_id));
    assert!(!player["current_hex"].is_null());
    assert!(!player["atlas"]["tiles"].as_array().unwrap().is_empty());
    assert!(
        player["atlas"]["tiles"].as_array().unwrap().len() < all["tiles"].as_array().unwrap().len()
    );
    let debug = format!("{chat_path}?fog=false&dungeon_fog=false");
    assert_eq!(body(get(&state, &debug).await)["atlas"], *all);
    assert_eq!(body(get(&state, &chat_path).await), player);
    assert!(!body(get(&state, "/state").await)
        .to_string()
        .contains(dungeon_id));

    let blocked = post(
        &state,
        &format!("{path}/regenerate"),
        json!({
            "seed":123, "base_revision":initial["revision"], "settings":{"width":30,"height":18}
        }),
    )
    .await;
    assert_eq!(blocked.0, StatusCode::GONE);
    assert_eq!(body(get(&state, &path).await), initial);
    architect_layout(
        &state,
        &id,
        json!({"seed":123, "settings":{"width":30,"height":18}}),
    );
    let updated = body(get(&state, &path).await);
    assert_ne!(updated["atlas"], *all);
    assert_eq!(body(get(&state, &debug).await)["atlas"], *all);
    let later = body(post(&state, "/chats", launch).await);
    let later_path = format!(
        "/chats/{}/atlas?fog=false&dungeon_fog=false",
        later["active_chat_id"].as_str().unwrap()
    );
    assert_eq!(
        body(get(&state, &later_path).await)["atlas"],
        updated["atlas"]
    );
    let (_, package) = get(&state, &format!("/worlds/{id}/export")).await;
    body(
        post_bytes(
            &state,
            "/library/import?overwrite=1",
            "application/zip",
            package,
        )
        .await,
    );
    assert_eq!(body(get(&state, &path).await), updated);
}

#[tokio::test]
async fn atlas_legacy_package_backfill_preserves_lore_and_version() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create_saved_world(&state, "Legacy").await;
    let path = state.world_store.world_dir(&id).join("world.json");
    let mut legacy: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(legacy.as_object_mut().unwrap().remove("atlas").is_some());
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let view = body(get(&state, &format!("/worlds/{id}/atlas")).await);
    assert!(!view["atlas"]["sites"].as_array().unwrap().is_empty());
    let mut migrated: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(migrated.as_object_mut().unwrap().remove("atlas").is_some());
    assert_eq!(legacy, migrated);

    let bad = tempfile::tempdir().unwrap();
    let mut broken = legacy;
    broken["atlas"] = json!({"map":{"settings":{"width":1000}}});
    std::fs::write(
        bad.path().join("world.json"),
        serde_json::to_vec(&broken).unwrap(),
    )
    .unwrap();
    let archive = gml_server::share::zip_dir(bad.path(), "").unwrap();
    let rejected = post_bytes(
        &state,
        "/library/import?overwrite=1",
        "application/zip",
        archive,
    )
    .await;
    assert_eq!(rejected.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        body(get(&state, &format!("/worlds/{id}/atlas")).await),
        view
    );
}
