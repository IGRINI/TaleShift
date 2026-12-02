use super::{
    create_saved_world, create_test_character, get, mock_state, post, post_bytes, STUB_PNG,
};
use axum::http::StatusCode;
use serde_json::{json, Value};

fn success(response: (StatusCode, Vec<u8>)) -> Value {
    let (status, data) = response;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&data));
    serde_json::from_slice(&data).unwrap()
}

fn revision(response: &Value) -> &str {
    response["revision"]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap()
}

fn site_by_kind<'a>(view: &'a Value, kind: &str) -> &'a Value {
    view["atlas"]["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["kind"] == kind)
        .unwrap()
}

fn site_by_id<'a>(view: &'a Value, id: &Value) -> Option<&'a Value> {
    view["atlas"]["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| &site["place_id"] == id)
}

fn ocean(view: &Value) -> &Value {
    view["atlas"]["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tile| tile["biome"] == "ocean")
        .unwrap()
}

#[tokio::test]
async fn manual_atlas_edits_survive_export_and_apply_only_to_future_campaigns() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create_saved_world(&state, "Marsh Coast").await;
    let url = format!("/worlds/{id}/atlas");
    let original = success(get(&state, &url).await);
    let preview = success(get(&state, &format!("{url}?fog=true&dungeon_fog=true")).await);
    assert_eq!(revision(&preview), revision(&original));
    let original_version = state.world_store.world_version(&id).unwrap();
    let hero = create_test_character(&state).await;
    let launch = json!({"world_id":id,"story_id":"procedural","character_id":hero,"activate":true});
    let first = success(post(&state, "/chats", launch.clone()).await);
    let first_id = first["active_chat_id"].as_str().unwrap();

    let city = site_by_kind(&original, "city");
    let dungeon = site_by_kind(&original, "dungeon");
    let ruin = site_by_kind(&original, "ruin");
    let mut island = ocean(&original).clone();
    island["biome"] = json!("plains");
    let evacuated = json!({"x":dungeon["x"], "y":dungeon["y"], "biome":"ocean"});
    let mut moved = dungeon.clone();
    moved["name"] = json!("Salt Vault");
    moved["x"] = island["x"].clone();
    moved["y"] = island["y"].clone();
    moved["floors"] = json!(4);
    let mut port = city.clone();
    port["buildings"]
        .as_array_mut()
        .unwrap()
        .push(json!("Tide Observatory"));
    let beacon = json!({
        "place_id":"atlas_e794bc807b004e35aafd89b2a7b94110", "kind":"landmark", "name":"Hollow Beacon",
        "x":ruin["x"], "y":ruin["y"], "buildings":[], "floors":null
    });
    let edited = success(post(&state, &format!("{url}/edit"), json!({
        "base_revision": revision(&original), "tiles":[island,evacuated], "sites":[moved,port,beacon],
        "removed_sites":[ruin["place_id"]],
    })).await);
    assert_ne!(revision(&edited), revision(&original));
    assert_eq!(
        state.world_store.world_version(&id).unwrap(),
        original_version + 1
    );
    assert_eq!(edited["seed"], original["seed"]);
    assert_eq!(edited["settings"], original["settings"]);
    for expected in [&moved, &port, &beacon] {
        assert_eq!(site_by_id(&edited, &expected["place_id"]), Some(expected));
    }
    assert!(site_by_id(&edited, &ruin["place_id"]).is_none());
    for tile in [island, evacuated] {
        assert!(edited["atlas"]["tiles"].as_array().unwrap().contains(&tile));
    }
    assert_eq!(success(get(&state, &url).await), edited);

    let (status, archive) = get(&state, &format!("/worlds/{id}/export")).await;
    assert_eq!(status, StatusCode::OK);
    success(
        post_bytes(
            &state,
            "/library/import?overwrite=1",
            "application/zip",
            archive,
        )
        .await,
    );
    assert_eq!(success(get(&state, &url).await), edited);

    let second = success(post(&state, "/chats", launch).await);
    let second_id = second["active_chat_id"].as_str().unwrap();
    for (chat, expected) in [(first_id, &original), (second_id, &edited)] {
        let response = success(
            get(
                &state,
                &format!("/chats/{chat}/atlas?fog=false&dungeon_fog=false"),
            )
            .await,
        );
        assert_eq!(response["atlas"], expected["atlas"]);
        assert!(response.get("revision").is_none());
    }
}

#[tokio::test]
async fn atlas_editor_rejects_invalid_batches_and_stale_concurrent_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create_saved_world(&state, "Reed Vale").await;
    let url = format!("/worlds/{id}/atlas");
    let save = format!("{url}/edit");
    let initial = success(get(&state, &url).await);
    let version = state.world_store.world_version(&id).unwrap();
    let mut city = site_by_kind(&initial, "city").clone();
    city["name"] = json!("East Market");
    let invalid = post(
        &state,
        &save,
        json!({
            "base_revision":revision(&initial), "sites":[city],
            "tiles":[{"x":city["x"],"y":city["y"],"biome":"ocean"}]
        }),
    )
    .await;
    assert_eq!(invalid.0, StatusCode::BAD_REQUEST);
    assert_eq!(success(get(&state, &url).await), initial);
    assert_eq!(state.world_store.world_version(&id).unwrap(), version);

    let mut village = site_by_kind(&initial, "village").clone();
    village["name"] = json!("Mist Crossing");
    let save_city = json!({"base_revision":revision(&initial),"sites":[city]});
    let save_village = json!({"base_revision":revision(&initial),"sites":[village]});
    let (left, right) = tokio::join!(
        post(&state, &save, save_city),
        post(&state, &save, save_village)
    );
    let winning_site = match (left.0, right.0) {
        (StatusCode::OK, StatusCode::CONFLICT) => &city,
        (StatusCode::CONFLICT, StatusCode::OK) => &village,
        statuses => panic!("expected exactly one committed edit, got {statuses:?}"),
    };
    let saved = success(get(&state, &url).await);
    assert_eq!(
        site_by_id(&saved, &winning_site["place_id"]),
        Some(winning_site)
    );
    let losing_site = if winning_site == &city {
        &village
    } else {
        &city
    };
    assert_eq!(
        site_by_id(&saved, &losing_site["place_id"]),
        site_by_id(&initial, &losing_site["place_id"])
    );
    assert_eq!(state.world_store.world_version(&id).unwrap(), version + 1);
    let repeated = success(
        post(
            &state,
            &save,
            json!({"base_revision":revision(&saved),"sites":[winning_site]}),
        )
        .await,
    );
    assert_eq!(repeated, saved);
    let regenerate = post(
        &state,
        &format!("{url}/regenerate"),
        json!({
            "seed":17, "settings":initial["settings"], "base_revision":revision(&initial)
        }),
    )
    .await;
    assert_eq!(regenerate.0, StatusCode::CONFLICT);
    assert_eq!(success(get(&state, &url).await), saved);
    assert_eq!(state.world_store.world_version(&id).unwrap(), version + 1);
}

#[tokio::test]
async fn atlas_editor_art_tracks_site_and_terrain_changes_across_campaigns() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create_saved_world(&state, "Painted Sea").await;
    let url = format!("/worlds/{id}/atlas");
    let save = format!("{url}/edit");
    let initial = success(get(&state, &url).await);
    let atlas = state.world_store.world_atlas(&id).unwrap().map;
    state
        .world_store
        .save_atlas_art(&id, &atlas, "png", STUB_PNG)
        .unwrap()
        .unwrap();
    let painted = success(get(&state, &url).await);
    let art = painted["art_url"]
        .as_str()
        .filter(|url| !url.is_empty())
        .unwrap();
    assert_eq!(revision(&painted), revision(&initial));
    let hero = create_test_character(&state).await;
    let launched = success(
        post(
            &state,
            "/chats",
            json!({
                "world_id":id, "story_id":"procedural", "character_id":hero, "activate":true
            }),
        )
        .await,
    );
    let campaign = format!(
        "/chats/{}/atlas",
        launched["active_chat_id"].as_str().unwrap()
    );
    let scoped_art = success(get(&state, &campaign).await);
    assert!(!scoped_art["art_url"].as_str().unwrap().is_empty());
    assert!(scoped_art.get("revision").is_none());
    let mut city = site_by_kind(&initial, "city").clone();
    city["name"] = json!("Tide Market");
    let labeled = success(
        post(
            &state,
            &save,
            json!({"base_revision":revision(&initial),"sites":[city]}),
        )
        .await,
    );
    assert_eq!(labeled["art_url"], "");
    let after_rename = success(get(&state, &campaign).await);
    assert_eq!(after_rename["art_url"], scoped_art["art_url"]);
    assert_eq!(after_rename["atlas"], scoped_art["atlas"]);
    let mut tile = ocean(&labeled).clone();
    tile["biome"] = json!("mountains");
    let repainted = success(
        post(
            &state,
            &save,
            json!({"base_revision":revision(&labeled),"tiles":[tile]}),
        )
        .await,
    );
    assert_eq!(repainted["art_url"], "");
    assert_eq!(success(get(&state, &url).await), repainted);
    let updated = state.world_store.world_atlas(&id).unwrap().map;
    let new_bytes = [STUB_PNG, b"new cartography"].concat();
    state
        .world_store
        .save_atlas_art(&id, &updated, "png", &new_bytes)
        .unwrap()
        .unwrap();
    let (status, archive) = get(&state, &format!("/worlds/{id}/export")).await;
    assert_eq!(status, StatusCode::OK);
    success(
        post_bytes(
            &state,
            "/library/import?overwrite=1",
            "application/zip",
            archive,
        )
        .await,
    );
    let old_campaign =
        success(get(&state, &format!("{campaign}?fog=false&dungeon_fog=false")).await);
    assert_eq!(old_campaign["art_url"], art);
    assert_eq!(get(&state, art).await.1, STUB_PNG);
    let studio = success(get(&state, &url).await);
    assert_ne!(studio["art_url"], old_campaign["art_url"]);
    assert_eq!(
        get(&state, studio["art_url"].as_str().unwrap()).await.1,
        new_bytes
    );
    assert!(old_campaign.get("campaign_art").is_none() && studio.get("campaign_art").is_none());
}
