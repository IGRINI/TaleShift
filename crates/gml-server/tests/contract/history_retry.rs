use super::*;

async fn turn(state: &AppState, body: &Value) -> Value {
    let (status, bytes) = post(state, "/turn", body.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let done = sse_payloads(std::str::from_utf8(&bytes).unwrap())
        .pop()
        .unwrap();
    assert_eq!(done["kind"], "done");
    assert_eq!(done["request_id"], body["request_id"]);
    done
}

fn snapshot(state: &AppState, chat_id: &str) -> String {
    state
        .store
        .load_chat("shared", chat_id)
        .unwrap()
        .payload_json()
}

async fn assert_superseded(state: &AppState, body: &Value) {
    let done = turn(state, body).await;
    assert_eq!(done["ok"], false);
    assert_eq!(done["retryable"], false);
    let id = body["request_id"].as_str().unwrap();
    let chat = body["chat_id"].as_str().unwrap();
    let stream = get(state, &format!("/turn/{id}/stream?chat_id={chat}")).await;
    let cancel = post(
        state,
        &format!("/turn/{id}/cancel"),
        json!({"chat_id":chat}),
    )
    .await;
    for (status, bytes) in [stream, cancel] {
        assert_eq!(status, StatusCode::CONFLICT);
        let response: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(response["code"], "history_changed");
    }
}

#[tokio::test]
async fn first_submission_from_a_stale_tab_cannot_overwrite_a_replaced_or_extended_tail() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let chat = seed_completed_turn_checkpoint(&state, "Look around");
    let mut stale = json!({"chat_id":chat,"request_id":"stale","text":"Read the map",
        "history":{"kind":"edit","turn":1,"expected_head":"seeded-turn"}});
    let mut current = stale.clone();
    current["request_id"] = json!("fresh");
    current["text"] = json!("Take the bridge");
    assert_eq!(turn(&state, &current).await["ok"], true);
    let before = snapshot(&state, &chat);
    let rejected = turn(&state, &stale).await;
    assert_eq!(rejected["ok"], false);
    assert_eq!(rejected["retryable"], false);
    assert_eq!(snapshot(&state, &chat), before);
    assert_eq!(turn(&state, &current).await["replayed"], true);

    stale["history"]["expected_head"] = json!("fresh");
    let new_turn = json!({"chat_id":chat,"request_id":"next","text":"Cross the river"});
    assert_eq!(turn(&state, &new_turn).await["turn"], 2);
    let before = snapshot(&state, &chat);
    assert_eq!(turn(&state, &stale).await["ok"], false);
    assert_eq!(snapshot(&state, &chat), before);
    stale["history"]["expected_head"] = json!("next");
    assert_eq!(turn(&state, &stale).await["ok"], true);
}

#[tokio::test]
async fn unread_stream_cannot_replay_an_edit_that_has_been_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let chat = seed_completed_turn_checkpoint(&state, "Look around");
    let edit = json!({"chat_id":chat,"request_id":"early","text":"Read the map",
        "history":{"kind":"edit","turn":1}});
    let unread = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/turn")
                .header("content-type", "application/json")
                .body(Body::from(edit.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unread.status(), StatusCode::OK);
    wait_for_committed_turn(&state, &chat, "early").await;
    let later = json!({"chat_id":chat,"request_id":"later","text":"Follow the path",
        "history":{"kind":"edit","turn":1}});
    assert_eq!(turn(&state, &later).await["ok"], true);
    let response = get(&state, &format!("/turn/early/stream?chat_id={chat}")).await;
    assert_eq!(response.0, StatusCode::CONFLICT);
    drop(unread);
}

#[tokio::test]
async fn delayed_edit_retry_cannot_truncate_newer_history_after_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let chat = seed_completed_turn_checkpoint(&state, "Look around");
    let early = json!({"chat_id":chat,"request_id":"early","text":"Read the map",
        "history":{"kind":"edit","turn":1}});
    let later = json!({"chat_id":chat,"request_id":"later","text":"Follow the path",
        "history":{"kind":"edit","turn":1}});
    assert_eq!(turn(&state, &early).await["ok"], true);
    assert_eq!(turn(&state, &later).await["ok"], true);
    let next = json!({"chat_id":chat,"request_id":"next","text":"Come back"});
    assert_eq!(turn(&state, &next).await["turn"], 2);
    let before = snapshot(&state, &chat);
    drop(state);

    let state = mock_state(&tmp);
    assert_superseded(&state, &early).await;
    let replay = turn(&state, &later).await;
    assert_eq!(replay["ok"], true);
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["turn"], 1);
    assert_eq!(snapshot(&state, &chat), before);
}

#[tokio::test]
async fn branching_receipt_follows_edits_to_the_destination_only() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let source = seed_completed_turn_checkpoint(&state, "Look around");
    let fork = json!({"chat_id":source,"request_id":"fork","text":"Turn left",
        "history":{"kind":"branch","turn":1}});
    let done = turn(&state, &fork).await;
    let branch = done["chat_id"].as_str().unwrap();
    assert_ne!(branch, source);
    let mut edit = json!({"chat_id":source,"request_id":"change","text":"Turn right",
        "history":{"kind":"edit","turn":1}});
    assert_eq!(turn(&state, &edit).await["ok"], true);
    let replay = turn(&state, &fork).await;
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["chat_id"], branch);
    let source_before = snapshot(&state, &source);

    edit["chat_id"] = json!(branch);
    assert_eq!(turn(&state, &edit).await["ok"], true);
    let branch_before = snapshot(&state, branch);
    assert_superseded(&state, &fork).await;
    assert_eq!(snapshot(&state, branch), branch_before);
    assert_eq!(snapshot(&state, &source), source_before);
    assert_eq!(state.store.list_chats("shared").unwrap().len(), 2);
}

#[tokio::test]
async fn stale_legacy_receipt_cannot_append_to_or_recreate_a_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let source = seed_completed_turn_checkpoint(&state, "Look around");
    let fork = json!({"chat_id":source,"request_id":"fork","text":"Turn left",
        "history":{"kind":"branch","turn":1}});
    let done = turn(&state, &fork).await;
    let branch = done["chat_id"].as_str().unwrap();
    let mut rt = state.store.load_chat("shared", branch).unwrap();
    let original = rt
        .transcript
        .iter_mut()
        .find(|row| row["request_id"] == "fork")
        .unwrap();
    original["request_id"] = json!("edited");
    state.store.save_owned(rt).unwrap();
    let before = snapshot(&state, branch);
    assert_superseded(&state, &fork).await;
    assert_eq!(snapshot(&state, branch), before);

    state.store.delete_chat("shared", branch).unwrap();
    assert_superseded(&state, &fork).await;
    assert_eq!(state.store.list_chats("shared").unwrap().len(), 1);
}
