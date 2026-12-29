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
async fn private_turns_remain_in_chat_but_never_reach_chapter_models() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let id = played(&state, false);
    let mut game = state.store.load_chat("shared", &id).unwrap();
    game.turn_count = 2;
    game.session.turn = 2;
    game.transcript.extend([
        json!({"turn":2,"event":{"kind":"player","data":"privatestart"}}),
        json!({"turn":2,"event":{"kind":"meta","data":{"scope":"romance"}}}),
        json!({"turn":2,"event":{"kind":"npc_speech","data":{"speech":"privatevoice"}}}),
        json!({"turn":2,"event":{"kind":"gm_narration","data":"privatefinish"}}),
    ]);
    let events = gml_server::payload::replay_events(&mut game);
    assert!(json!(events).to_string().contains("privatevoice"));
    assert!(!public_text(&events).contains("private"));
    state.store.save_owned(game).unwrap();
    let sources = [(1, id, 2)];
    for query in ["privatevoice", "privatefinish", "privatestart"] {
        assert!(state
            .store
            .chapter_snippets("shared", &sources, query)
            .unwrap()
            .is_empty());
    }
    let public = state
        .store
        .chapter_snippets("shared", &sources, "key")
        .unwrap();
    assert_eq!(public.len(), 1);
    assert!(public[0].1.contains("key"));
    assert!(!public[0].1.contains("private"));
}

#[tokio::test]
async fn manual_chapter_keeps_the_autosave_and_scoped_memories() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let source = played(&state, false);
    let mut game = state.store.load_chat("shared", &source).unwrap();
    for (key, task) in [
        ("picture/map", "Handout"),
        ("picture/hero", "Picture"),
        ("place/town", "Asset"),
    ] {
        game.visual_assets
            .pending
            .insert(key.into(), json!({"task":{(task):{}}}));
    }
    state.store.save_owned(game).unwrap();
    state
        .store
        .save_character_notes("shared", &source, "Check the desk", 0)
        .unwrap();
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
    assert_eq!(
        state.store.character_notes("shared", id).unwrap().0,
        "Check the desk"
    );
    assert_eq!(bundle["active_chat_id"], id);
    assert_eq!(bundle["state"]["chapters"][0]["source_chat_id"], source);
    assert_eq!(bundle["state"]["chapters"][0]["title"], "The crossroads");
    assert!(!bundle["state"]["chapters"].to_string().contains("secret"));
    let saved = state.store.load_chat("shared", &source).unwrap();
    assert!(saved.title.starts_with("Автосохранение") || saved.title.starts_with("Autosave"));
    assert_eq!(saved.to_payload(), old.to_payload());
    assert_eq!(saved.rewindable_turns, vec![1]);
    let next = state.store.load_chat("shared", id).unwrap();
    assert_eq!(next.visual_assets.pending.len(), 1);
    assert!(next.visual_assets.pending.contains_key("place/town"));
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
    let (status, _) = post(&state, "/settings", json!({"gm_context_tokens":128000})).await;
    assert_eq!(status, StatusCode::OK);
    let source = played(&state, true);
    let request = json!({"request_id":"cross","chat_id":source,"text":"Turn left"});
    let (_, bytes) = post(&state, "/turn", request.clone()).await;
    let frames = sse_payloads(&String::from_utf8(bytes).unwrap());
    assert_eq!(frames.first().unwrap()["kind"], "chapter_check");
    let progress = frames
        .iter()
        .filter(|e| e["kind"] == "compact_progress")
        .map(|e| &e["data"])
        .collect::<Vec<_>>();
    assert_eq!(progress.first().unwrap()["scope"], "chapter");
    assert_eq!(progress.first().unwrap()["total"], 6);
    assert_eq!(progress.first().unwrap()["completed"], 0);
    assert_eq!(progress[6]["completed"], 6);
    assert!(progress[1]["eta_seconds"].is_number());
    assert!(progress.last().unwrap().is_null());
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
    assert!(!next.payload_json().contains("compact_progress"));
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
async fn manual_chapter_streams_counts_and_returns_the_committed_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let source = played(&state, false);
    let response = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/chats/{source}/chapter"))
                .header("accept", "text/event-stream")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.headers()["content-type"],
        "text/event-stream; charset=utf-8"
    );
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let frames = sse_payloads(std::str::from_utf8(&bytes).unwrap());
    assert_eq!(frames[0]["kind"], "compact_progress");
    assert_eq!(frames[0]["data"]["total"], 2);
    assert_eq!(frames[2]["data"]["completed"], 2);
    assert_eq!(frames.last().unwrap()["kind"], "done");
    let result = frames.iter().find(|f| f["kind"] == "result").unwrap();
    assert_eq!(result["data"]["ok"], true);
    let current = state.store.get_active("shared").unwrap();
    assert_ne!(source, current);
    assert_eq!(result["data"]["active_chat_id"], current);
    assert!(!result["data"]["transcript"]
        .to_string()
        .contains("compact_progress"));
}

#[tokio::test]
async fn context_presets_apply_to_open_chats_and_survive_reload() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let source = played(&state, true);
    let mut game = state.store.load_chat("shared", &source).unwrap();
    game.session.chapter_pending_limit = Some(128_000);
    state.store.save_owned(game).unwrap();
    for limit in [128_000, 256_000, 512_000, 1_000_000] {
        let (status, bytes) = post(
            &state,
            "/settings",
            json!({"settings":{"gm_context_tokens":limit}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let result: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            result["settings_options"]["gm_context_tokens"],
            json!([128000, 256000, 512000, 1000000])
        );
        assert_eq!(result["settings"]["gm_context_tokens"], limit);
        let gm = &result["state"]["context_usage"]["gm"];
        assert_eq!(gm["limit"], limit);
        assert_eq!(gm["chapter_pending"], limit == 128_000);
        let reopened = RuntimeSettings::new(&state.config, state.settings.settings_path().into());
        assert_eq!(reopened.gm_context_tokens(None), limit);
    }
    for invalid in [json!(123456), json!(0), json!("128K"), json!(null)] {
        assert_eq!(
            post(&state, "/settings", json!({"gm_context_tokens":invalid}))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(state.settings.gm_context_tokens(None), 1_000_000);
    }
    let (_, turn) = post_turn_text(&state, "Stay here").await;
    assert_eq!(assert_successful_done(&turn)["chat_id"], source);
    let after = state.store.load_chat("shared", &source).unwrap();
    assert_eq!(after.session.chapter_pending_limit, None);
    assert!(after.session.chapters.is_empty());
    assert!(after.payload_json().contains("private notes"));
    let stream = sse_payloads(&turn);
    let total = stream.iter().find(|f| f["kind"] == "meta_total").unwrap();
    assert_eq!(total["data"]["context"]["gm"]["limit"], 1_000_000);
}

#[tokio::test]
async fn advertised_model_window_limits_the_selected_budget_and_a_legacy_check_expires() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let source = played(&state, false);
    let game = state.store.load_chat("shared", &source).unwrap();
    let mut payload = game.to_payload();
    payload["session"]["chapter_pending"] = json!(true);
    let mut restored = state
        .store
        .runtime_from_payload(
            "shared",
            &source,
            &payload.to_string(),
            game.title,
            game.preview,
            game.created_at,
            game.updated_at,
            game.turn_count,
        )
        .unwrap();
    restored.session.compaction.model_window = Some(500_000);
    let result = gml_server::payload::state(&mut restored, &state.config, &state.settings);
    assert_eq!(result["settings"]["gm_context_tokens"], 512_000);
    assert_eq!(result["context_usage"]["gm"]["limit"], 500_000);
    assert_eq!(result["context_usage"]["gm"]["chapter_pending"], false);
    restored.session.set_context_budget(128_000);
    assert_eq!(restored.session.compaction.gm_history_tokens, 128_000);
}

#[tokio::test]
async fn previous_gm_usage_prevents_early_chapters_and_double_compaction() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let source = played(&state, true);
    let mut game = state.store.load_chat("shared", &source).unwrap();
    game.session
        .gm_messages
        .push(json!({"role":"user","content":"more notes ".repeat(10000)}));
    game.session
        .gm_messages
        .push(json!({"role":"user","content":"last move"}));
    game.session
        .gm_messages
        .push(json!({"role":"assistant","content":"Done"}));
    game.transcript
        .push(json!({"turn":1,"event":{"kind":"meta","data":{"scope":"gm","in":80546,"out":250}}}));
    state.store.save_owned(game).unwrap();
    let (_, bytes) = post(&state, "/settings", json!({"gm_context_tokens":128000})).await;
    let result: Value = serde_json::from_slice(&bytes).unwrap();
    let gm = &result["state"]["context_usage"]["gm"];
    assert!(gm["history"].as_i64().unwrap() > 128000);
    assert_eq!(gm["request"], 80796);
    let (_, turn) = post_turn_text(&state, "Continue").await;
    assert_eq!(assert_successful_done(&turn)["chat_id"], source);
    assert!(!turn.contains("chapter_check"));
    let after = state.store.load_chat("shared", &source).unwrap();
    assert!(after.payload_json().contains("private notes"));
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
