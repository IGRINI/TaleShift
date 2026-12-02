use crate::{build_router, create_saved_world, get, mock_state, post, post_bytes, AppState};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

#[path = "bestiary_generation.rs"]
mod generation;

#[path = "bestiary_revisions.rs"]
mod revisions;

#[path = "world_bestiary_links.rs"]
mod world_links;

const PIXEL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLbtAAAAABJRU5ErkJggg==";

fn ok((status, body): (StatusCode, Vec<u8>)) -> Value {
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap()
}

async fn make_book(app: &AppState, name: &str, style: &str) -> String {
    let response = ok(post(
        app,
        "/bestiaries",
        json!({"name":name,"style_override":style}),
    )
    .await);
    response["collection"]["id"].as_str().unwrap().to_string()
}

async fn mutate(app: &AppState, method: &str, path: &str, body: Value) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let response = build_router(app.clone()).oneshot(req).await.unwrap();
    let status = response.status();
    (
        status,
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
}

#[tokio::test]
async fn selected_collection_supports_edit_search_membership_and_atomic_import() {
    let dir = tempfile::tempdir().unwrap();
    let app = mock_state(&dir);
    let id = make_book(&app, "Fen", "ink").await;
    let root = format!("/bestiaries/{id}");
    let cards = format!("{root}/creatures");
    let copy = make_book(&app, "Birds", "chalk").await;
    let other = format!("/bestiaries/{copy}");
    let mut card = ok(get(&app, "/bestiary/deer").await)["creature"].clone();
    card["id"] = json!("marsh_doeling");
    card["name"] = json!("Marsh doeling");
    ok(post(&app, &cards, card.clone()).await);
    let detail = format!("{cards}/marsh_doeling");
    assert_eq!(
        ok(get(&app, &detail).await)["creature"]["image"],
        card["image"]
    );
    ok(post(
        &app,
        &format!("{other}/members"),
        json!({"ids":["marsh_doeling"]}),
    )
    .await);
    card["name"] = json!("Amber doe");
    card.as_object_mut().unwrap().remove("image");
    ok(mutate(&app, "PUT", &detail, card.clone()).await);
    let visible = ok(get(&app, &format!("{other}/creatures?q=amber&limit=1")).await);
    assert_eq!(visible["creatures"][0]["name"], "Amber doe");
    assert_eq!(
        visible["creatures"][0]["image"],
        format!("/bestiary/marsh_doeling/image?bestiary_id={copy}")
    );
    card["id"] = json!("rename");
    assert_eq!(
        mutate(&app, "PUT", &detail, card.clone()).await.0,
        StatusCode::BAD_REQUEST
    );
    let invalid = json!({"format":"taleshift.bestiary.v1","creatures":[card,{"id":"invalid"}]});
    assert_eq!(
        post(&app, &format!("{root}/import"), invalid).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(get(&app, "/bestiary/rename").await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        post(
            &app,
            &format!("{root}/members"),
            json!({"ids":["deer","absent"]})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, &format!("{cards}/deer")).await.0,
        StatusCode::NOT_FOUND
    );
    ok(mutate(&app, "DELETE", &detail, Value::Null).await);
    assert_eq!(get(&app, &detail).await.0, StatusCode::NOT_FOUND);
    assert!(
        ok(get(&app, &format!("{other}/creatures/marsh_doeling")).await)["creature"]["image"]
            .is_string()
    );
    ok(mutate(
        &app,
        "PUT",
        &root,
        json!({"name":"Fens","style_override":"gouache"}),
    )
    .await);
    let export = ok(get(&app, &format!("{root}/export")).await);
    assert_eq!(export["creatures"], json!([]));
    let restored = ok(post(&app, "/bestiaries/import", export).await);
    assert_eq!(restored["collection"]["style_override"], "gouache");
    assert_ne!(restored["collection"]["id"], id);
    ok(mutate(&app, "DELETE", &root, Value::Null).await);
    assert_eq!(get(&app, &root).await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&app, &cards).await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&app, "/bestiary/marsh_doeling").await.0, StatusCode::OK);
}

#[tokio::test]
async fn scoped_portrait_round_trips_through_books_and_world_packages() {
    let dir = tempfile::tempdir().unwrap();
    let app = mock_state(&dir);
    let id = make_book(&app, "Winter", "woodcuts").await;
    let book = format!("/bestiaries/{id}");
    let dst = make_book(&app, "Other", "chalk").await;
    let image = format!("/bestiary/deer/image?bestiary_id={id}");
    assert_eq!(
        post(&app, &image, json!({"image":PIXEL})).await.0,
        StatusCode::NOT_FOUND
    );
    let canonical = ok(get(&app, "/bestiary/deer").await)["creature"]["image"].clone();
    let old_pack = ok(get(&app, "/bestiary/export?id=deer").await);
    ok(post(&app, &format!("{book}/import"), old_pack).await);
    ok(post(&app, &image, json!({"image":PIXEL})).await);
    assert!(get(&app, &image).await.1.starts_with(b"\x89PNG"));
    let export = ok(get(&app, &format!("{book}/export")).await);
    assert_eq!(export["collection"]["style_override"], "woodcuts");
    assert_eq!(export["creatures"][0]["image"], PIXEL);
    ok(post(&app, &format!("/bestiaries/{dst}/import"), export.clone()).await);
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{dst}")).await)["collection"]["style_override"],
        "chalk"
    );
    let restored = ok(post(&app, "/bestiaries/import", export).await);
    let path = format!(
        "/bestiaries/{}/creatures/deer",
        restored["collection"]["id"].as_str().unwrap()
    );
    assert_eq!(ok(get(&app, &path).await)["creature"]["image"], PIXEL);
    let world = create_saved_world(&app, "Tundra").await;
    ok(post(
        &app,
        &format!("{book}/assign"),
        json!({"world_id":world,"ids":["deer"]}),
    )
    .await);
    let world_card = ok(get(&app, &format!("/bestiary/deer?world_id={world}")).await);
    assert_eq!(world_card["creature"]["image"], PIXEL);
    assert_eq!(
        ok(get(&app, "/bestiary/deer").await)["creature"]["image"],
        canonical
    );
    ok(post(&app, &image, json!({"image":""})).await);
    assert_eq!(get(&app, &image).await.0, StatusCode::NOT_FOUND);
    let unillustrated = ok(get(&app, &format!("{book}/export")).await);
    ok(post(&app, &format!("/bestiaries/{dst}/import"), unillustrated).await);
    assert_eq!(
        get(&app, &format!("/bestiary/deer/image?bestiary_id={dst}"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert!(get(&app, &format!("/bestiary/deer/image?world_id={world}"))
        .await
        .1
        .starts_with(b"\x89PNG"));
    let (status, archive) = get(&app, &format!("/worlds/{world}/export")).await;
    assert_eq!(status, StatusCode::OK);
    let second_dir = tempfile::tempdir().unwrap();
    let second = mock_state(&second_dir);
    ok(post_bytes(&second, "/library/import", "application/zip", archive).await);
    assert_eq!(
        ok(get(&second, &format!("/bestiary/deer?world_id={world}")).await)["creature"]["image"],
        PIXEL
    );
}

#[tokio::test]
async fn creature_image_briefs_follow_the_book_membership_and_archive() {
    let dir = tempfile::tempdir().unwrap();
    let app = mock_state(&dir);
    let a = make_book(&app, "Northern", "woodcuts").await;
    let b = make_book(&app, "Southern", "ink").await;
    let card = format!("/bestiaries/{a}/creatures/deer");
    let prompt = format!("{card}/image-prompt");
    assert_eq!(
        mutate(&app, "PUT", &prompt, json!({"prompt":"unknown"}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    for book in [&a, &b] {
        ok(post(
            &app,
            &format!("/bestiaries/{book}/members"),
            json!({"ids":["deer"]}),
        )
        .await);
    }
    let description = "A solitary white stag among birches, seen from below.";
    ok(mutate(&app, "PUT", &prompt, json!({"prompt":description})).await);
    let detail = ok(get(&app, &card).await)["creature"].clone();
    assert_eq!(detail["image_prompt"], description);
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{a}/creatures")).await)["creatures"][0]["image_prompt"],
        description
    );
    assert!(
        ok(get(&app, &format!("/bestiaries/{b}/creatures/deer")).await)["creature"]["image_prompt"]
            .is_null()
    );
    let mut variant = detail.clone();
    variant["id"] = json!("ivory_stag");
    variant["name"] = json!("Ivory stag");
    ok(post(&app, &format!("/bestiaries/{a}/creatures"), variant).await);
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{a}/creatures/ivory_stag")).await)["creature"]
            ["image_prompt"],
        description
    );
    let archive = ok(get(&app, &format!("/bestiaries/{a}/export")).await);
    assert_eq!(archive["image_prompts"]["deer"], description);
    ok(post(&app, &format!("/bestiaries/{b}/import"), archive.clone()).await);
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{b}/creatures/deer")).await)["creature"]["image_prompt"],
        description
    );
    let restored = ok(post(&app, "/bestiaries/import", archive).await)["collection"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{restored}/creatures/deer")).await)["creature"]
            ["image_prompt"],
        description
    );
    ok(mutate(&app, "PUT", &prompt, json!({"prompt":" "})).await);
    assert!(ok(get(&app, &card).await)["creature"]["image_prompt"].is_null());
}

#[tokio::test]
async fn concurrent_species_edits_from_two_books_protect_the_other_edit() {
    let dir = tempfile::tempdir().unwrap();
    let app = mock_state(&dir);
    let a = make_book(&app, "Lake", "ink").await;
    let b = make_book(&app, "River", "").await;
    for book in [&a, &b] {
        ok(post(
            &app,
            &format!("/bestiaries/{book}/members"),
            json!({"ids":["deer"]}),
        )
        .await);
    }
    let first = format!("/bestiaries/{a}/creatures/deer");
    let second = format!("/bestiaries/{b}/creatures/deer");
    let original = ok(get(&app, &first).await)["creature"].clone();
    let mut renamed = original.clone();
    renamed["name"] = json!("Reed deer");
    let mut trained = original.clone();
    trained["skills"]["swimming"] = json!(4);
    ok(mutate(
        &app,
        "PUT",
        &first,
        json!({"creature":renamed,"expected":original}),
    )
    .await);
    assert_eq!(
        mutate(
            &app,
            "PUT",
            &second,
            json!({"creature":trained,"expected":original})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let current = ok(get(&app, &second).await)["creature"].clone();
    assert_eq!(current["name"], "Reed deer");
    assert_ne!(current["skills"]["swimming"], 4);
    ok(post(
        &app,
        &format!("/bestiary/deer/image?bestiary_id={b}"),
        json!({"image":PIXEL}),
    )
    .await);
    trained["name"] = current["name"].clone();
    ok(mutate(
        &app,
        "PUT",
        &second,
        json!({"creature":trained,"expected":current}),
    )
    .await);
    let merged = ok(get(&app, &second).await)["creature"].clone();
    assert_eq!(merged["image"], PIXEL);
    assert_eq!(merged["name"], "Reed deer");
    assert_eq!(merged["skills"]["swimming"], 4);
}

#[tokio::test]
async fn scoped_image_writes_and_membership_copies_respect_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let app = mock_state(&dir);
    let world = create_saved_world(&app, "Woodland").await;
    let custom_world = format!("/bestiary/deer/image?world_id={world}");
    let source = make_book(&app, "Lakes", "ink").await;
    let dest = make_book(&app, "Peaks", "chalk").await;
    let source_image = format!("/bestiary/deer/image?bestiary_id={source}");
    let dest_image = format!("/bestiary/deer/image?bestiary_id={dest}");
    let selection = json!({"ids":["deer"],"source_bestiary_id":source});
    let add = format!("/bestiaries/{dest}/members");
    ok(post(
        &app,
        &format!("/bestiaries/{source}/members"),
        json!({"ids":["deer"]}),
    )
    .await);
    ok(post(&app, &source_image, json!({"image":PIXEL})).await);
    ok(post(&app, &add, selection.clone()).await);
    assert!(get(&app, &dest_image).await.1.starts_with(b"\x89PNG"));
    ok(post(&app, &dest_image, json!({"image":""})).await);
    ok(post(&app, &add, selection).await);
    assert_eq!(get(&app, &dest_image).await.0, StatusCode::NOT_FOUND);
    let conflicting = format!("{source_image}&world_id={world}");
    assert_eq!(
        post(&app, &conflicting, json!({"image":""})).await.0,
        StatusCode::BAD_REQUEST
    );
    ok(post(&app, &custom_world, json!({"image":PIXEL})).await);
    assert_eq!(
        get(&app, &custom_world).await.1,
        get(&app, &source_image).await.1
    );
    ok(post(&app, &custom_world, json!({"image":""})).await);
    assert_eq!(get(&app, &custom_world).await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&app, "/bestiary/deer/image").await.0, StatusCode::OK);
    assert_eq!(get(&app, &source_image).await.0, StatusCode::OK);
}

#[tokio::test]
async fn text_generation_records_its_selected_collection_and_world() {
    let dir = tempfile::tempdir().unwrap();
    let app = mock_state(&dir);
    let world = create_saved_world(&app, "Grove").await;
    let id = make_book(&app, "Grazers", "").await;
    let created = ok(post(
        &app,
        "/bestiary/generate",
        json!({"brief":"A family of marsh grazers","count":2,"world_id":world,"collection_id":id}),
    )
    .await);
    let ids = created["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    for species in ids {
        assert_eq!(
            get(&app, &format!("/bestiaries/{id}/creatures/{species}"))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            get(&app, &format!("/bestiary/{species}?world_id={world}"))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            get(&app, &format!("/bestiaries/default/creatures/{species}"))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }
}
