use super::{create_saved_world, create_test_character, get, mock_state, post};
use axum::http::StatusCode;
use gml_world::atlas::{AtlasHex, AtlasView, SiteKind};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn success(response: (StatusCode, Vec<u8>)) -> Value {
    let (status, data) = response;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&data));
    serde_json::from_slice(&data).unwrap()
}

fn atlas(response: &Value) -> AtlasView {
    serde_json::from_value(response["atlas"].clone()).unwrap()
}

#[tokio::test]
async fn waterways_are_clipped_to_charted_hexes_and_survive_in_the_campaign_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let app = mock_state(&tmp);
    let id = create_saved_world(&app, "Salt and tributaries").await;
    let path = format!("/worlds/{id}/atlas");
    let initial = success(
        post(
            &app,
            &format!("{path}/regenerate"),
            json!({
                "seed":42, "settings":{"river_density":3,"lake_density":3,"island_density":3},
                "illustrate":false
            }),
        )
        .await,
    );
    let full = atlas(&initial);
    assert!(!full.geography.lakes.is_empty() && !full.geography.islands.is_empty());
    let river = full.geography.rivers.first().unwrap();
    let port = full
        .sites
        .iter()
        .find(|site| full.port_ids.contains(&site.place_id))
        .unwrap();
    assert_eq!(port.kind, SiteKind::City);
    for building in ["harbor", "shipyard", "warehouse"] {
        assert!(port.buildings.iter().any(|b| b == building));
    }

    let preview = atlas(&success(
        get(
            &app,
            &format!(
                "{path}?fog=true&dungeon_fog=true&preview_x={}&preview_y={}",
                river.from.x, river.from.y
            ),
        )
        .await,
    ));
    let known: BTreeSet<AtlasHex> = preview.tiles.iter().map(|t| t.hex()).collect();
    assert!(preview.geography.rivers.contains(river));
    assert!(preview.geography.rivers.len() < full.geography.rivers.len());
    for segment in &preview.geography.rivers {
        assert!(known.contains(&segment.from) && known.contains(&segment.to));
    }
    assert!(preview
        .geography
        .lakes
        .iter()
        .chain(&preview.geography.islands)
        .all(|hex| known.contains(hex)));

    let hero = create_test_character(&app).await;
    let chat = success(
        post(
            &app,
            "/chats",
            json!({
                "world_id":id, "story_id":"procedural", "character_id":hero, "activate":true
            }),
        )
        .await,
    );
    let campaign = format!("/chats/{}/atlas", chat["active_chat_id"].as_str().unwrap());
    let response = success(get(&app, &campaign).await);
    let player = atlas(&response);
    let current: AtlasHex = serde_json::from_value(response["current_hex"].clone()).unwrap();
    let expected: BTreeSet<_> = full
        .tiles
        .iter()
        .map(|t| t.hex())
        .filter(|hex| hex.distance(current) <= 1)
        .collect();
    assert_eq!(
        player
            .tiles
            .iter()
            .map(|t| t.hex())
            .collect::<BTreeSet<_>>(),
        expected
    );
    for river in &player.geography.rivers {
        assert!(expected.contains(&river.from) && expected.contains(&river.to));
    }
    let simpler = success(
        post(
            &app,
            &format!("{path}/regenerate"),
            json!({
                "seed":42,"base_revision":initial["revision"],
                "settings":{"river_density":0,"lake_density":0,"island_density":0},
                "illustrate":false
            }),
        )
        .await,
    );
    let dry = atlas(&simpler).geography;
    assert!(dry.rivers.is_empty() && dry.lakes.is_empty() && dry.islands.is_empty());
    assert_eq!(
        atlas(&success(
            get(&app, &format!("{campaign}?fog=false&dungeon_fog=false")).await
        )),
        full
    );
}
