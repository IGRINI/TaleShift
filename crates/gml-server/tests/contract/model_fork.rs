use super::*;
use gml_orchestrator::session::NpcClientState;

#[tokio::test]
async fn provider_switch_copies_the_current_game_and_rewinds_on_the_new_binding() {
    let tmp = tempfile::tempdir().unwrap();
    let state = competing_connector_state(&tmp);
    let scope = gml_server::chat_scope_id();
    let source = state.store.get_active(&scope).unwrap();
    let mut game = state.store.load_chat(&scope, &source).unwrap();
    game.title = "Observatory".into();
    game.session.world.scene.title = "Observatory".into();
    game.session.client_session_id = "source-session".into();
    game.session.client_thread_id = "source-thread".into();
    let message = json!({"role":"assistant","content":"I found a key.","tool_calls":[],
        "_gml_xai_reasoning":{"items":["provider-private"]}});
    game.session.gm_messages.push(message.clone());
    game.session
        .npc_messages
        .insert("cartographer".into(), vec![message.clone()]);
    game.session
        .character_generator_messages
        .push(message.clone());
    game.session
        .location_generator_messages
        .push(message.clone());
    let old_child = NpcClientState {
        model: "model-a".into(),
        session_id: "old-npc".into(),
        thread_id: "old-thread".into(),
    };
    game.session
        .npc_client_state
        .insert("cartographer".into(), old_child.clone());
    game.session.location_generator_client_state = old_child;
    let checkpoint = TurnCheckpoint::capture(&game, 1, "find", "Find the key").unwrap();
    game.turn_count = 1;
    game.transcript
        .push(json!({"turn":1,"event":{"kind":"player","data":{"text":"Find the key"}}}));
    state
        .store
        .save_owned_with_checkpoint(game, checkpoint)
        .unwrap();
    let original = state.store.load_chat(&scope, &source).unwrap().to_payload();
    let path = format!("/chats/{source}/fork");
    let target = json!({"connector_id":"connector-b","model_id":"model-b"});
    let (status, _) = post(
        &state,
        &path,
        json!({"connector_id":"connector-b","model_id":"missing"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        state.store.active_chat_id(&scope).unwrap().as_deref(),
        Some(source.as_str())
    );
    let (status, bytes) = post(&state, &path, target.clone()).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let bundle: Value = serde_json::from_slice(&bytes).unwrap();
    let id = bundle["active_chat_id"].as_str().unwrap();
    assert_ne!(id, source);
    assert_eq!(bundle["state"]["model_binding"], target);
    assert_eq!(bundle["chats"].as_array().unwrap().len(), 2);
    let mut copy = state.store.load_chat(&scope, id).unwrap();
    assert_eq!(copy.turn_count, 1);
    assert_eq!(copy.rewindable_turns, vec![1]);
    assert_eq!(copy.to_payload()["transcript"], original["transcript"]);
    assert_eq!(
        copy.to_payload()["session"]["world"],
        original["session"]["world"]
    );
    assert_ne!(copy.session.client_thread_id, "source-thread");
    assert_eq!(
        copy.session.ensure_location_generator_client().model(),
        "model-b"
    );
    for history in [
        &copy.session.gm_messages,
        &copy.session.npc_messages["cartographer"],
        &copy.session.character_generator_messages,
        &copy.session.location_generator_messages,
    ] {
        let last = history.last().unwrap();
        assert_eq!(last["content"], message["content"]);
        assert_eq!(last["tool_calls"], message["tool_calls"]);
        assert!(last.get("_gml_xai_reasoning").is_none());
    }
    let (status, _) = post(&state, &path, target.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    state.store.rewind_chat_to_turn(&scope, id, 1).unwrap();
    let rewound = state.store.load_chat(&scope, id).unwrap();
    assert_eq!(rewound.turn_count, 0);
    assert_eq!(
        serde_json::to_value(rewound.session.model_binding()).unwrap(),
        target
    );
    assert_ne!(rewound.session.client_session_id, "source-session");
    assert!(rewound
        .session
        .gm_messages
        .last()
        .unwrap()
        .get("_gml_xai_reasoning")
        .is_none());
    assert_eq!(
        state.store.load_chat(&scope, &source).unwrap().to_payload(),
        original
    );
}
