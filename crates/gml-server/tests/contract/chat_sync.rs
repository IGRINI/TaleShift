use super::*;
use std::time::Duration;
use tokio::time::timeout;

async fn sync(state: &AppState, id: &str, since: Option<&str>) -> Value {
    let query = since
        .map(|s| format!("?since={}", urlencoding::encode(s)))
        .unwrap_or_default();
    let path = format!("/chats/{id}/sync{query}");
    let (status, bytes) = get(state, &path).await;
    assert_eq!(status, StatusCode::OK);
    let data: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(data["ok"], true);
    assert_eq!(data["chat_id"], id);
    data
}

#[tokio::test]
async fn waiting_clients_discover_the_same_turn_and_catch_up_after_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, gate) = gated_turn_state(&tmp);
    let id = state.store.get_active("shared").unwrap();
    let initial = sync(&state, &id, None).await;
    let since = initial["chat"]["revision"].as_str().unwrap();
    let waiting = sync(&state, &id, Some(since));
    tokio::pin!(waiting);
    assert!(timeout(Duration::from_millis(100), &mut waiting)
        .await
        .is_err());

    let response = start_turn_response(&state, &id, "Look around", "live-sync").await;
    timeout(Duration::from_secs(3), gate.started.notified())
        .await
        .unwrap();
    let live = timeout(Duration::from_secs(2), waiting).await.unwrap();
    assert_eq!(live["turn"]["request_id"], "live-sync");
    assert_eq!(live["turn"]["text"], "Look around");
    assert!(live.get("transcript").is_none());
    assert!(live.get("state").is_none());
    let late = timeout(Duration::from_secs(2), sync(&state, &id, None))
        .await
        .unwrap();
    assert_eq!(late["turn"], live["turn"]);
    assert_eq!(late["transcript"], initial["transcript"]);
    assert_eq!(late["chat"]["revision"], since);

    gate.release.notify_one();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert_successful_done(std::str::from_utf8(&bytes).unwrap());
    let saved = timeout(Duration::from_secs(2), sync(&state, &id, Some(since)))
        .await
        .unwrap();
    assert_ne!(saved["chat"]["revision"], since);
    assert_eq!(saved["state"]["visuals"]["turn"], 1);
    assert_eq!(saved["transcript"]["events"][0]["request_id"], "live-sync");
    assert!(saved.get("turn").is_none());
}

#[tokio::test]
async fn sync_is_scoped_to_the_open_game_and_notices_same_length_edits_and_resets() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let (_, bytes) = post(&state, "/chats", json!({"story_id":"narrative-ferry"})).await;
    let chat: Value = serde_json::from_slice(&bytes).unwrap();
    let id = seed_completed_turn_checkpoint(&state, "Look around");
    let before = sync(&state, &id, None).await;
    let since = before["chat"]["revision"].as_str().unwrap();
    let (_, bytes) = post(
        &state,
        "/turn",
        json!({
            "chat_id":id, "request_id":"replacement", "text":"Open the door",
            "history":{"kind":"edit", "turn":1}
        }),
    )
    .await;
    assert_successful_done(std::str::from_utf8(&bytes).unwrap());
    let edited = timeout(Duration::from_secs(2), sync(&state, &id, Some(since)))
        .await
        .unwrap();
    assert_eq!(edited["chat"]["turn_count"], before["chat"]["turn_count"]);
    assert_ne!(edited["chat"]["revision"], since);
    assert_eq!(
        edited["transcript"]["events"][0]["request_id"],
        "replacement"
    );

    let waiting = sync(&state, &id, edited["chat"]["revision"].as_str());
    tokio::pin!(waiting);
    assert!(timeout(Duration::from_millis(100), &mut waiting)
        .await
        .is_err());
    let (status, _) = post(&state, "/cmd", json!({"cmd":"reset", "chat_id":id})).await;
    assert_eq!(status, StatusCode::OK);
    let reset = timeout(Duration::from_secs(2), waiting).await.unwrap();
    assert_eq!(reset["transcript"]["events"], json!([]));
    assert_eq!(reset["chat"]["revision"], chat["chat"]["revision"]);

    let (_, _) = post(&state, "/chats", json!({"story_id":"narrative-ferry"})).await;
    let other = seed_completed_turn_checkpoint(&state, "Walk along the river");
    assert_ne!(id, other);
    let saved = sync(&state, &id, None).await;
    assert_eq!(saved["state"]["visuals"]["chat_id"], id);
    assert_eq!(saved["transcript"]["events"], json!([]));
    let (_, bytes) = get(&state, &format!("/state?chat_id={id}")).await;
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["visuals"]["chat_id"],
        id
    );
    assert_eq!(
        get(&state, "/chats/missing/sync").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(state.store.active_chat_id("shared").unwrap(), Some(other));
}
