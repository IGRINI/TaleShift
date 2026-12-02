use super::{architect_result, get, install_identity_spy, mock_state, post};
use axum::http::StatusCode;
use gml_types::ParsedCall;
use serde_json::{json, Value};

#[tokio::test]
async fn architect_configure_relabels_biomes_and_rescales_the_map_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    state
        .settings
        .update(json!({"image_enabled":false}).as_object());
    let spy = install_identity_spy(&mut state);
    let id = super::create_saved_world(&state, "High canopy").await;
    let previous = state.world_store.world_atlas(&id).unwrap().map;
    let mut palette = previous.biomes.clone();
    let forest = palette.iter_mut().find(|b| b.id == "forest").unwrap();
    forest.name = "Crystal canopy".into();
    forest.description = "Trees grow translucent leaves".into();
    forest.color = "#7840A0".into();
    spy.lock()
        .unwrap()
        .scripted_calls
        .push_back(ParsedCall::new(
            "world_map",
            json!({"action":"configure","settings":{"km_per_hex":700},"biomes":palette})
                .as_object()
                .unwrap()
                .clone(),
            "configure",
        ));
    let (_, stream) = post(&state, "/world-architect/chat", json!({
        "message":"Scale each hex to seven hundred kilometres and tint the tree canopy.","world_id":id
    })).await;
    assert_eq!(architect_result(&stream)["ok"], true);
    let current = state.world_store.world_atlas(&id).unwrap().map;
    assert_eq!(current.settings.km_per_hex, 700);
    assert_eq!(current.seed, previous.seed);
    assert_eq!(current.sites, previous.sites);
    assert_eq!(current.tiles, previous.tiles);
    assert_eq!(current.biomes, palette);
}

#[tokio::test]
async fn world_architect_operates_the_new_package_map_across_rulesets() {
    for mode in ["dnd_legacy", "narrative_v1"] {
        let tmp = tempfile::tempdir().unwrap();
        let mut state = mock_state(&tmp);
        let spy = install_identity_spy(&mut state);
        state
            .settings
            .update(json!({"image_enabled":false, "response_language":"ru"}).as_object());
        {
            let mut spy = spy.lock().unwrap();
            for (id, args) in [
                (
                    "generate",
                    json!({"action":"generate","seed":81,
                        "settings":{"height":30,"river_density":0,"lake_density":3,"island_density":1},"illustrate":false}),
                ),
                ("inspect", json!({"action":"inspect"})),
            ] {
                spy.scripted_calls.push_back(ParsedCall::new(
                    "world_map",
                    args.as_object().unwrap().clone(),
                    id,
                ));
            }
        }
        let palette = json!([
            {"id":"seas","name":"Purple seas","color":"#781070","terrain":"ocean","description":"An amethyst ocean"},
            {"id":"ground","name":"Glass fields","color":"#b9edde","terrain":"plains","description":"Opaque glass grass"}
        ]);
        let (status, stream) = post(&state, "/world-architect/chat", json!({
            "ruleset_id":mode, "message":"Make this map thirty rows tall.",
            "draft":{"title":"Glassworld","world_lore":{"name":"Glassworld","public_premise":"Glass under an empty sky."}},
            "atlas_generation":{"settings":{"width":97,"height":24,"km_per_hex":230},"biomes":palette,"illustrate":false}
        })).await;
        assert_eq!(status, StatusCode::OK);
        let result = architect_result(&stream);
        let id = result["world_id"]
            .as_str()
            .expect("world architect completed");
        assert_eq!(
            state.world_store.get_world(id).unwrap()["atlas_content_locale"],
            "ru"
        );
        let (_, body) = get(&state, &format!("/worlds/{id}/atlas")).await;
        let actual: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(actual["seed"], 81, "{mode}: {result}");
        assert_eq!(actual["settings"]["height"], 30);
        assert_eq!(actual["settings"]["width"], 97);
        assert_eq!(actual["settings"]["km_per_hex"], 230);
        assert_eq!(actual["settings"]["river_density"], 0);
        assert_eq!(actual["settings"]["lake_density"], 3);
        assert_eq!(actual["settings"]["island_density"], 1);
        assert!(actual["atlas"]["geography"]["rivers"]
            .as_array()
            .unwrap()
            .is_empty());
        let spy = spy.lock().unwrap();
        let schema = spy.tools[0]
            .as_array()
            .unwrap()
            .iter()
            .find(|schema| schema["function"]["name"] == "world_map")
            .unwrap();
        assert_eq!(
            schema["function"]["parameters"]["properties"]["action"]["enum"],
            json!(["inspect", "configure", "generate"])
        );
        let last = spy.messages.last().unwrap().as_array().unwrap();
        let read = last
            .iter()
            .find(|msg| msg["tool_call_id"] == "inspect")
            .unwrap();
        let details: Value = serde_json::from_str(read["content"].as_str().unwrap()).unwrap();
        assert_eq!(details["world_id"], id);
        assert_eq!(details["initial_creation"], true);
        assert_eq!(details["biomes"], palette);
        assert_eq!(details["tiles"], 97 * 30);
        for (total, feature) in [
            ("river_segments", "rivers"),
            ("lake_hexes", "lakes"),
            ("small_island_hexes", "islands"),
        ] {
            assert_eq!(
                details[total],
                actual["atlas"]["geography"][feature]
                    .as_array()
                    .unwrap()
                    .len()
            );
        }
    }
}

#[tokio::test]
async fn world_architect_can_order_illustration_without_replacing_terrain() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let (_, stream) = post(
        &state,
        "/world-architect/chat",
        json!({
            "message":"Create a test map","atlas_generation":{"seed":95,"illustrate":false}
        }),
    )
    .await;
    let created = architect_result(&stream);
    let id = created["world_id"].as_str().unwrap();
    let previous = state.world_store.world_atlas(id).unwrap().map;
    spy.lock()
        .unwrap()
        .scripted_calls
        .push_back(ParsedCall::new(
            "world_map",
            json!({"action":"illustrate"}).as_object().unwrap().clone(),
            "draw",
        ));
    let (_, stream) = post(
        &state,
        "/world-architect/chat",
        json!({"world_id":id,"message":"Draw that map."}),
    )
    .await;
    assert_eq!(architect_result(&stream)["calls"][0]["name"], "world_map");
    let spy = spy.lock().unwrap();
    let schema = spy.tools[0]
        .as_array()
        .unwrap()
        .iter()
        .find(|schema| schema["function"]["name"] == "world_map")
        .unwrap();
    assert!(
        schema["function"]["parameters"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("illustrate"))
    );
    let message = spy
        .messages
        .last()
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|msg| msg["tool_call_id"] == "draw")
        .unwrap();
    let reported: Value = serde_json::from_str(message["content"].as_str().unwrap()).unwrap();
    assert_eq!(reported["seed"], previous.seed);
    assert_eq!(reported["initial_creation"], false);
    assert!(!reported["illustration"].is_null());
    assert_eq!(state.world_store.world_atlas(id).unwrap().map, previous);
}
