use super::*;
use gml_orchestrator::chapters::{prepare, public_text, recall};

fn played(state: &AppState, long: bool) -> String {
    let source = state.store.get_active("shared").unwrap();
    let mut game = state.store.load_chat("shared", &source).unwrap();
    game.title = "Observatory".into();
    game.session.world.scene.title = "Observatory".into();
    game.session.client_session_id = "old-session".into();
    game.session.client_thread_id = "old-thread".into();
    let cp = TurnCheckpoint::capture(&game, 1, "arrival", "Take the key").unwrap();
    game.session.turn = 1;
    game.turn_count = 1;
    game.session.gm_summary = "Old campaign memory".into();
    game.session.gm_messages = vec![
        json!({"role":"user","content":"Take the key"}),
        json!({"role":"assistant","content":if long {"private notes ".repeat(24000)} else {"private notes".into()}}),
    ];
    game.session.npc_messages.insert(
        "friend".into(),
        vec![json!({"role":"user","content":"secret promise"})],
    );
    game.session
        .npc_summaries
        .insert("friend".into(), "prior knowledge".into());
    game.transcript = vec![
        json!({"turn":1,"request_id":"arrival","event":{"kind":"player","data":"Take the key"}}),
        json!({"turn":1,"event":{"kind":"gm_thinking","data":"secret intention"}}),
        json!({"turn":1,"event":{"kind":"gm_tool_result","data":"hidden lore"}}),
        json!({"turn":1,"event":{"kind":"gm_narration","data":"A key falls from the desk."}}),
        json!({"turn":1,"event":{"kind":"npc_speech","agent":"Friend","data":{"speech":"Take it!","claims":["secret"]}}}),
        json!({"turn":1,"event":{"kind":"player_options","data":{"options":["Go home"]}}}),
    ];
    state.store.save_owned_with_checkpoint(game, cp).unwrap();
    source
}

#[tokio::test]
async fn manual_chapter_keeps_the_autosave_and_scoped_memories() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let source = played(&state, false);
    let mut old = state.store.load_chat("shared", &source).unwrap();
    let text = public_text(&gml_server::payload::replay_events(&mut old));
    assert_eq!(
        text,
        "Player: Take the key\nGM: A key falls from the desk.\nFriend: Take it!"
    );
    let path = format!("/chats/{source}/chapter");
    let (status, data) = post(&state, &path, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&data));
    let bundle: Value = serde_json::from_slice(&data).unwrap();
    let id = bundle["chat"]["id"].as_str().unwrap();
    assert_ne!(id, source);
    assert_eq!(bundle["active_chat_id"], id);
    assert_eq!(bundle["state"]["chapters"][0]["source_chat_id"], source);
    assert_eq!(bundle["state"]["chapters"][0]["title"], "The crossroads");
    assert!(!bundle["state"]["chapters"].to_string().contains("secret"));
    let saved = state.store.load_chat("shared", &source).unwrap();
    assert!(saved.title.starts_with("Автосохранение") || saved.title.starts_with("Autosave"));
    assert_eq!(saved.to_payload(), old.to_payload());
    assert_eq!(saved.rewindable_turns, vec![1]);
    let next = state.store.load_chat("shared", id).unwrap();
    assert!(next.rewindable_turns.is_empty());
    assert_eq!(next.turn_count, 1);
    assert_eq!(next.session.turn, old.session.turn);
    assert_eq!(
        next.to_payload()["session"]["world"],
        old.to_payload()["session"]["world"]
    );
    assert_eq!(next.session.model_binding(), old.session.model_binding());
    assert_ne!(next.session.client_thread_id, old.session.client_thread_id);
    assert_eq!(next.session.npc_messages, old.session.npc_messages);
    assert_eq!(next.session.npc_summaries, old.session.npc_summaries);
    assert!(next.session.gm_messages.is_empty());
    assert!(next.session.gm_summary.contains("crossroads"));
    assert_eq!(next.transcript.len(), 1);
    assert_eq!(next.transcript[0]["event"]["kind"], "player_options");
    let sources = [(1, source.clone(), 1)];
    let hits = state
        .store
        .chapter_snippets("shared", &sources, "key")
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].1.contains("desk"));
    for query in ["secret", "hidden"] {
        assert!(state
            .store
            .chapter_snippets("shared", &sources, query)
            .unwrap()
            .is_empty());
    }
    assert!(state
        .store
        .chapter_snippets("other", &sources, "key")
        .unwrap()
        .is_empty());
    assert_eq!(
        recall(&next.session.chapters, &json!({"query":"CROSSROADS"}))["chapters"][0]["number"],
        1
    );
    assert_eq!(post(&state, &path, json!({})).await.0, StatusCode::CONFLICT);
    assert_eq!(
        post(&state, &format!("/chats/{id}/chapter"), json!({}))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (_, turn) = post_turn_text(&state, "Turn left").await;
    assert_eq!(assert_successful_done(&turn)["turn"], 2);
    let updated = state.store.load_chat("shared", id).unwrap();
    assert!(gml_agents::is_snapshot_message(
        &updated.session.gm_messages[0]
    ));
    assert_eq!(updated.rewindable_turns, vec![2]);
    assert_eq!(
        post(&state, &format!("/chats/{id}/chapter"), json!({}))
            .await
            .0,
        StatusCode::OK
    );
    let current = state.store.get_active("shared").unwrap();
    let third = state.store.load_chat("shared", &current).unwrap();
    assert_eq!(third.session.chapters.len(), 2);
    assert_eq!(third.session.chapters[1].source_chat_id, id);
    assert_eq!(third.session.chapters[0].source_chat_id, source);
}

#[tokio::test]
async fn automatic_chapter_is_atomic_with_the_action_and_replays_once() {
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = fail_first_turn_state(&dir);
    let source = played(&state, true);
    let request = json!({"request_id":"cross","chat_id":source,"text":"Turn left"});
    let (_, bytes) = post(&state, "/turn", request.clone()).await;
    let frames = sse_payloads(&String::from_utf8(bytes).unwrap());
    assert_eq!(frames.first().unwrap()["kind"], "chapter_check");
    assert_eq!(frames.last().unwrap()["ok"], false);
    assert_eq!(state.store.get_active("shared").unwrap(), source);
    assert_eq!(state.store.list_chats("shared").unwrap().len(), 1);
    assert_eq!(
        state.store.load_chat("shared", &source).unwrap().title,
        "Observatory"
    );
    let (_, bytes) = post(&state, "/turn", request.clone()).await;
    let done = assert_successful_done(&String::from_utf8(bytes).unwrap());
    let id = done["chat_id"].as_str().unwrap();
    assert_ne!(id, source);
    assert_eq!(state.store.get_active("shared").unwrap(), id);
    let next = state.store.load_chat("shared", id).unwrap();
    assert_eq!(next.session.chapters.len(), 1);
    assert_eq!(next.rewindable_turns, vec![2]);
    let (_, bytes) = get(&state, "/state").await;
    let current: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(current["context_usage"]["gm"]["request"].as_i64().unwrap() > 0);
    assert_eq!(current["chapters"][0]["number"], 1);
    assert_eq!(
        next.transcript
            .iter()
            .filter(|row| row["event"]["kind"] == "player")
            .count(),
        1
    );
    assert!(!next.payload_json().contains("private notes"));
    let (_, bytes) = post(&state, "/turn", request).await;
    let replay = sse_payloads(&String::from_utf8(bytes).unwrap());
    assert_eq!(replay.len(), 1);
    assert_eq!(replay[0]["replayed"], true);
    assert_eq!(replay[0]["chat_id"], id);
    let (_, bytes) = get(&state, &format!("/turn/cross/stream?chat_id={source}")).await;
    let attached = sse_payloads(&String::from_utf8(bytes).unwrap());
    assert_eq!(attached.last().unwrap()["chat_id"], id);
    assert_eq!(state.store.list_chats("shared").unwrap().len(), 2);
    let old = state.store.load_chat("shared", &source).unwrap();
    assert_eq!(old.turn_count, 1);
    assert!(old.payload_json().contains("private notes"));
}

#[tokio::test]
async fn malformed_recap_and_stale_chapter_never_replace_a_game() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = mock_state(&dir);
    let id = played(&state, false);
    let (mut original, source) = state.store.load_chapter_source("shared", &id).unwrap();
    let visible = public_text(&gml_server::payload::replay_events(&mut original));
    let handoff = prepare(&original.session, visible, "en", true)
        .await
        .unwrap()
        .unwrap();
    let commit = state
        .store
        .stage_chapter(&mut original, source, handoff)
        .unwrap();
    let mut updated = state.store.load_chat("shared", &id).unwrap();
    updated.session.gm_summary = "another saved turn".into();
    state.store.save_owned(updated).unwrap();
    assert!(matches!(
        state.store.commit_chapter(original, commit, None),
        Err(gml_persistence::StoreError::HistoryChanged { .. })
    ));
    install_identity_spy(&mut state);
    let (status, _) = post(&state, &format!("/chats/{id}/chapter"), json!({})).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(state.store.list_chats("shared").unwrap().len(), 1);
    assert_eq!(state.store.get_active("shared").unwrap(), id);
    let saved = state.store.load_chat("shared", &id).unwrap();
    assert_eq!(saved.title, "Observatory");
    assert_eq!(saved.session.gm_summary, "another saved turn");
}
