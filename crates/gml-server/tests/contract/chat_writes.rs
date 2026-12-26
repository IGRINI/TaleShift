use super::*;

async fn seeded_story(state: &AppState) -> String {
    let (status, _) = post(state, "/chats", json!({"story_id":"narrative-ferry"})).await;
    assert_eq!(status, StatusCode::OK);
    seed_completed_turn_checkpoint(state, "Look around")
}

#[tokio::test]
async fn commands_reject_an_absent_or_inactive_target_without_changing_either_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let a = seeded_story(&state).await;
    let b = seeded_story(&state).await;
    let snapshot = |id: &str| state.store.load_chat("shared", id).unwrap().payload_json();
    let before = (snapshot(&a), snapshot(&b));
    for cmd in ["reset", "constraint", "event"] {
        let mut body = json!({"cmd":cmd,"arg":"No dragons"});
        for invalid in [Value::Null, json!("   "), json!(123)] {
            body["chat_id"] = invalid;
            assert_eq!(
                post(&state, "/cmd", body.clone()).await.0,
                StatusCode::BAD_REQUEST
            );
        }
        body["chat_id"] = json!(a);
        let (status, bytes) = post(&state, "/cmd", body).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap()["code"],
            "history_changed"
        );
    }
    assert_eq!(
        post(&state, "/cmd", json!({"cmd":"reset"})).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!((snapshot(&a), snapshot(&b)), before);
    assert_eq!(state.store.active_chat_id("shared").unwrap().unwrap(), b);
    let (status, bytes) = post(
        &state,
        "/cmd",
        json!({"cmd":"event","arg":"Fog","chat_id":b}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let data: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(data["state"]["visuals"]["chat_id"], b);
    let saved = state.store.load_chat("shared", &b).unwrap();
    assert_eq!(saved.session.world.hidden_events.last().unwrap(), "Fog");
    assert_eq!(snapshot(&a), before.0);
}

#[tokio::test]
async fn active_chat_is_checked_again_inside_the_command_transaction() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let a = seeded_story(&state).await;
    let mut pending = state.store.take_for_update("shared", &a).unwrap();
    pending.turn_count = 0;
    pending.transcript.clear();
    let b = seeded_story(&state).await;
    assert!(matches!(
        state.store.commit_active_command(pending, true),
        Err(gml_persistence::StoreError::HistoryChanged { .. })
    ));
    for id in [&a, &b] {
        let saved = state.store.load_chat("shared", id).unwrap();
        assert_eq!(saved.turn_count, 1);
        assert_eq!(saved.rewindable_turns, [1]);
    }
}

#[tokio::test]
async fn reset_clears_checkpoints_and_blocks_old_edits_even_after_new_turns() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = seeded_story(&state).await;
    let edit = json!({"text":"Open the door","chat_id":id,"request_id":"before-reset",
                      "history":{"kind":"edit","turn":1}});
    let (_, bytes) = post(&state, "/turn", edit.clone()).await;
    assert_successful_done(std::str::from_utf8(&bytes).unwrap());
    let (_, stream) = post_turn_text(&state, "Enter").await;
    assert_successful_done(&stream);
    let (status, bytes) = post(&state, "/cmd", json!({"cmd":"reset","chat_id":id})).await;
    assert_eq!(status, StatusCode::OK);
    let data: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(data["state"]["visuals"]["chat_id"], id);
    let reset = state.store.load_chat("shared", &id).unwrap();
    assert_eq!(reset.turn_count, 0);
    assert!(reset.transcript.is_empty());
    assert!(reset.rewindable_turns.is_empty());
    let mut stale = edit.clone();
    stale["request_id"] = json!("stale-window");
    stale["history"]["turn"] = json!(2);
    let (_, bytes) = post(&state, "/turn", stale).await;
    assert_eq!(
        sse_payloads(std::str::from_utf8(&bytes).unwrap())
            .last()
            .unwrap()["ok"],
        false
    );
    let (_, stream) = post_turn_text(&state, "New start").await;
    assert_eq!(assert_successful_done(&stream)["turn"], 1);
    let before = state.store.load_chat("shared", &id).unwrap().payload_json();
    let (_, bytes) = post(&state, "/turn", edit).await;
    assert_eq!(
        sse_payloads(std::str::from_utf8(&bytes).unwrap())
            .last()
            .unwrap()["ok"],
        false
    );
    assert_eq!(
        state.store.load_chat("shared", &id).unwrap().payload_json(),
        before
    );
}

#[tokio::test]
async fn failed_reset_never_reaches_cache_or_the_next_successful_save() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = seeded_story(&state).await;
    let load = || state.store.load_chat("shared", &id).unwrap();
    let before = load();
    let db = rusqlite::Connection::open(state.store.db_path()).unwrap();
    db.execute_batch(
        "CREATE TRIGGER refuse_update BEFORE UPDATE ON dialog_chats
         BEGIN SELECT RAISE(FAIL, 'simulate failed chat write'); END;",
    )
    .unwrap();
    let reset = json!({"cmd":"reset","chat_id":id});
    let (status, _) = post(&state, "/cmd", reset).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    db.execute_batch("DROP TRIGGER refuse_update;").unwrap();

    assert_eq!(load().payload_json(), before.payload_json());
    let (status, transcript) = get(&state, "/transcript").await;
    assert_eq!(status, StatusCode::OK);
    let transcript: Value = serde_json::from_slice(&transcript).unwrap();
    assert_eq!(transcript["events"][0]["request_id"], "seeded-turn");
    let command = json!({"cmd":"constraint","arg":"Keep the door open","chat_id":id});
    assert_eq!(post(&state, "/cmd", command).await.0, StatusCode::OK);
    let saved = load();
    assert_eq!(saved.turn_count, before.turn_count);
    assert_eq!(saved.transcript, before.transcript);
    assert_eq!(saved.rewindable_turns, before.rewindable_turns);
    assert_eq!(
        saved.session.world.constraints.last().map(String::as_str),
        Some("Keep the door open")
    );
}

#[tokio::test]
async fn rejected_debug_edit_does_not_attempt_a_write() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = seed_completed_turn_checkpoint(&state, "Look around");
    let db = rusqlite::Connection::open(state.store.db_path()).unwrap();
    db.execute_batch(
        "CREATE TRIGGER refuse_update BEFORE UPDATE ON dialog_chats
         BEGIN SELECT RAISE(FAIL, 'unexpected write'); END;",
    )
    .unwrap();
    let (status, _) = post(&state, "/debug/npc", json!({"id":"missing_actor"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(state.store.load_chat("shared", &id).unwrap().turn_count, 1);
}
