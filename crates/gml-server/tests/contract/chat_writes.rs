use super::*;

async fn seeded_story(state: &AppState) -> String {
    let (status, _) = post(state, "/chats", json!({"story_id":"frozen-harbor"})).await;
    assert_eq!(status, StatusCode::OK);
    seed_completed_turn_checkpoint(state, "Look around")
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
