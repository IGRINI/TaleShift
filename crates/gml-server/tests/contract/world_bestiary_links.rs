use super::{make_book, mutate, ok};
use crate::{get, mock_state, post, post_bytes};
use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn whole_books_follow_membership_keep_individuals_and_travel_with_worlds() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let source = mock_state(&a);
    let destination = mock_state(&b);
    let book = make_book(&source, "Reed Marsh", "Woodcut").await;
    let book_url = format!("/bestiaries/{book}");
    let spec = json!({"title":"Sunken delta","draft":true,"bestiary_collection_ids":[book]});
    let created = ok(post(&source, "/worlds", spec.clone()).await);
    let world = created["world"]["id"].as_str().unwrap();
    let world_url = format!("/worlds/{world}");
    assert_eq!(created["world"]["bestiary_collection_ids"], json!([book]));
    let list = format!("/bestiary?world_id={world}");
    assert!(ok(get(&source, &list).await)["creatures"]
        .as_array()
        .unwrap()
        .is_empty());
    ok(post(
        &source,
        &format!("{book_url}/members"),
        json!({"ids":["deer"]}),
    )
    .await);
    let card = ok(get(&source, &format!("/bestiary/deer?world_id={world}")).await);
    assert_eq!(card["creature"]["id"], "deer");
    ok(post(
        &source,
        "/bestiaries/default/assign",
        json!({"world_id":world, "ids":["dragon"]}),
    )
    .await);
    let cards = ok(get(&source, &list).await);
    assert_eq!(cards["creatures"].as_array().unwrap().len(), 2);
    assert_eq!(
        get(&source, &format!("/bestiary/orc_sentry?world_id={world}"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let creature = source
        .store
        .bestiary_for_encounter(world, "deer")
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(creature.id, "deer");
    let (style, _, _) = source
        .store
        .bestiary_image_context(None, Some(world), "deer")
        .unwrap();
    assert_eq!(style, "Woodcut");
    let result = post(
        &source,
        &world_url,
        json!({"draft":true,"bestiary_collection_ids":["missing_book"]}),
    )
    .await;
    assert_eq!(result.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        source.world_store.get_world(world).unwrap()["bestiary_collection_ids"],
        json!([book])
    );
    assert_eq!(
        mutate(&source, "DELETE", &book_url, json!({})).await.0,
        StatusCode::BAD_REQUEST
    );

    let (status, zip) = get(&source, &format!("{world_url}/export")).await;
    assert_eq!(status, StatusCode::OK);
    ok(post_bytes(
        &destination,
        "/library/import",
        "application/zip",
        zip.clone(),
    )
    .await);
    assert_eq!(
        destination.store.bestiary_collection(&book).unwrap().name,
        "Reed Marsh"
    );
    assert_eq!(
        ok(get(&destination, &list).await)["creatures"],
        cards["creatures"]
    );
    ok(mutate(
        &destination,
        "DELETE",
        &format!("{book_url}/creatures/deer"),
        json!({}),
    )
    .await);
    assert_eq!(
        get(&destination, &format!("/bestiary/deer?world_id={world}"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    ok(post_bytes(
        &destination,
        "/library/import?overwrite=1",
        "application/zip",
        zip,
    )
    .await);
    assert!(destination
        .store
        .bestiary_for_encounter(world, "deer")
        .unwrap()
        .is_none());
    assert!(destination
        .store
        .bestiary_for_encounter(world, "dragon")
        .unwrap()
        .is_some());

    let saved = ok(post(
        &source,
        &world_url,
        json!({"draft":true,"bestiary_collection_ids":[]}),
    )
    .await);
    assert_eq!(saved["world"]["bestiary_collection_ids"], json!([]));
    ok(mutate(&source, "DELETE", &book_url, json!({})).await);
    assert!(source
        .store
        .bestiary_for_encounter(world, "orc_sentry")
        .unwrap()
        .is_some());
}
