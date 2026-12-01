use super::{create_saved_world, get, mock_state, post, post_bytes};
use axum::http::StatusCode;
use serde_json::{json, Value};

#[path = "bestiary_collections.rs"]
mod collections;

fn value(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

#[tokio::test]
async fn bestiary_baked_story_transports_assigned_and_referenced_species() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let source = mock_state(&a);
    let destination = mock_state(&b);
    let world = create_saved_world(&source, "River").await;
    let other = create_saved_world(&source, "Cloud").await;
    let (_, bytes) = get(&source, "/bestiary/export?id=deer").await;
    let mut creature = value(&bytes)["creatures"][0].clone();
    creature["id"] = json!("river_deer");
    assert_eq!(
        post(
            &source,
            "/bestiary/import",
            json!({"world_id":world,"creature":creature})
        )
        .await
        .0,
        StatusCode::OK
    );
    creature["id"] = json!("cloud_deer");
    assert_eq!(
        post(
            &source,
            "/bestiary/import",
            json!({"world_id":other,"creature":creature})
        )
        .await
        .0,
        StatusCode::OK
    );
    creature["id"] = json!("wandering_stag");
    assert_eq!(
        post(&source, "/bestiary/import", json!({"creature":creature}))
            .await
            .0,
        StatusCode::OK
    );
    let (status, invalid) = post(&source,"/stories",json!({"world_id":world,"title":"Lost herd","plot":{"scene":{"creatures":[{"id":"doe","template_id":"cloud_deer"}]}}})).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "{}",
        String::from_utf8_lossy(&invalid)
    );
    let (created, bytes) = post(
        &source,
        "/stories",
        json!({"kind":"authored","world_id":world,"title":"Crossing","plot":{"scene":{"creatures":[{"id":"Doe","template_id":"wandering_stag"}]}}}),
    )
    .await;
    assert_eq!(
        created,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let story = value(&bytes)["story"]["id"].as_str().unwrap().to_string();
    let (status, archive) = get(&source, &format!("/stories/{story}/export?bake=1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        post_bytes(
            &destination,
            "/library/import",
            "application/zip",
            archive.clone()
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        get(
            &destination,
            &format!("/bestiary/river_deer?world_id={world}")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        get(&destination, "/bestiary/cloud_deer").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(
            &destination,
            &format!("/bestiary/wandering_stag?world_id={world}")
        )
        .await
        .0,
        StatusCode::OK
    );
    creature["id"] = json!("local_deer");
    assert_eq!(
        post(
            &destination,
            "/bestiary/import",
            json!({"world_id":world,"creature":creature})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        post_bytes(
            &destination,
            "/library/import",
            "application/zip",
            archive.clone()
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        get(
            &destination,
            &format!("/bestiary/local_deer?world_id={world}")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        post_bytes(
            &destination,
            "/library/import?overwrite=1",
            "application/zip",
            archive
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        get(
            &destination,
            &format!("/bestiary/local_deer?world_id={world}")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn bestiary_generated_group_can_be_reused_in_another_world() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let first = create_saved_world(&state, "Delta").await;
    let other = create_saved_world(&state, "Tundra").await;
    let (_, response) = get(&state, "/bestiary?biome=forest&aggression=0&max_strength=2").await;
    assert_eq!(value(&response)["creatures"][0]["id"], "deer");
    let (status, response) = post(
        &state,
        "/bestiary/generate",
        json!({"brief":"A family of marsh grazers","count":2,"world_id":first}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&response)
    );
    let created = value(&response);
    let ids: Vec<_> = created["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    let (status, response) = get(
        &state,
        &format!("/bestiary?group=wetland%20fauna&world_id={other}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value(&response)["creatures"], json!([]));
    let (status, response) = post(
        &state,
        "/bestiary/export",
        json!({"world_id":first,"ids":ids}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pack = value(&response);
    for _ in 0..2 {
        assert_eq!(
            post(
                &state,
                "/bestiary/import",
                json!({"world_id":other,"pack":pack})
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    let (_, response) = get(
        &state,
        &format!("/bestiary?world_id={other}&q=GRAZER&limit=1"),
    )
    .await;
    let listed = value(&response);
    assert_eq!(listed["has_more"], true);
    assert_eq!(listed["creatures"].as_array().unwrap().len(), 1);
    let (_, response) = get(
        &state,
        &format!("/bestiary?world_id={other}&q=grazer&limit=1&offset=1"),
    )
    .await;
    assert_eq!(value(&response)["has_more"], false);
    let (_, response) = get(&state, "/bestiary?faction=orc_watch&min_strength=4").await;
    assert_eq!(value(&response)["creatures"][0]["id"], "orc_sentry");
    assert_eq!(
        get(&state, "/bestiary?min_strength=8&max_strength=2")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn bestiary_pack_is_atomic_and_image_survives_world_export() {
    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let origin = mock_state(&source);
    let destination = mock_state(&target);
    let world = create_saved_world(&origin, "Moss").await;
    let (_, bytes) = get(&origin, "/bestiary/export?id=deer").await;
    let mut entry = value(&bytes)["creatures"][0].clone();
    entry["id"] = json!("moss_hart");
    entry["groups"] = json!(["Мхи"]);
    entry["image"]=json!("data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLbtAAAAABJRU5ErkJggg==");
    let (status, bytes) = post(
        &origin,
        "/bestiary/import",
        json!({"world_id":world,"creature":entry}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let (status, bytes) = get(&origin, &format!("/worlds/{world}/export")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        post_bytes(&destination, "/library/import", "application/zip", bytes)
            .await
            .0,
        StatusCode::OK
    );
    let (status, data) = get(
        &destination,
        &format!("/bestiary/moss_hart?world_id={world}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value(&data)["creature"], entry);
    let (status, bytes) = get(&destination, "/bestiary/moss_hart/image").await;
    assert_eq!(status, StatusCode::OK);
    assert!(bytes.starts_with(b"\x89PNG"));
    let mut new = entry.clone();
    new["id"] = json!("fresh");
    let mut conflict = entry.clone();
    conflict["strength"] = json!(6);
    let result = post(
        &destination,
        "/bestiary/import",
        json!({"pack":{"format":"taleshift.bestiary.v1","creatures":[new,conflict]}}),
    )
    .await;
    assert_eq!(result.0, StatusCode::CONFLICT);
    assert_eq!(
        get(&destination, "/bestiary/fresh").await.0,
        StatusCode::NOT_FOUND
    );
    for bad_image in [
        "https://example.invalid/a.png",
        "data:text/html;base64,Zm9v",
        "data:image/png;base64,Zm9v",
    ] {
        let mut bad = new.clone();
        bad["image"] = json!(bad_image);
        assert_eq!(
            post(&destination, "/bestiary/import", bad).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let (_, bytes) = get(
        &destination,
        &format!(
            "/bestiary?world_id={world}&group={}",
            urlencoding::encode("мхи")
        ),
    )
    .await;
    assert_eq!(
        value(&bytes)["creatures"][0]["image"],
        format!("/bestiary/moss_hart/image?world_id={world}")
    );
    assert_eq!(
        post(
            &destination,
            "/bestiary/moss_hart/image",
            json!({"image":""})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        get(&destination, "/bestiary/moss_hart/image").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post(
            &destination,
            "/bestiary/moss_hart/image",
            json!({"image":entry["image"]})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, bytes) = get(&destination, "/bestiary/export?id=moss_hart").await;
    assert_eq!(value(&bytes)["creatures"][0], entry);
}
