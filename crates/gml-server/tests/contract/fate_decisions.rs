use super::*;

#[tokio::test]
async fn a_fate_decision_replays_by_its_original_input_and_only_displays_its_label() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    install_identity_spy(&mut state);
    let (status, _) = post(
        &state,
        "/chats",
        json!({
            "ruleset_id":"fate_condensed_v1", "story_id":"fate-ash-harbor"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let decision = r#"/fate {"op":"inspect","args":{},"label":"Study the harbor"}"#;
    let request = "fate-inspection-receipt";
    let (_, first) = post_turn_request(&state, decision, Some(request)).await;
    let first = assert_successful_done(&first);
    let (_, second) = post_turn_request(&state, decision, Some(request)).await;
    let second = sse_payloads(&second).pop().expect("replay receipt");
    assert_eq!(second["kind"], "done");
    assert_eq!(second["ok"], true);
    assert_eq!(second["replayed"], true);
    assert_eq!(first["turn"], second["turn"]);
    let (_, history) = get(&state, "/transcript").await;
    let data: Value = serde_json::from_slice(&history).unwrap();
    let player = data["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "player")
        .unwrap();
    assert_eq!(player["data"], "Study the harbor");
    assert!(player.get("request_hash").is_none());
    let chat_id = first["chat_id"].as_str().unwrap();
    let rt = state.store.load_chat("shared", chat_id).unwrap();
    assert!(rt.session.events.iter().all(|e| e.speech != "Study the harbor"));
    let (_, wrong) = post_turn_request(&state, "Study the harbor", Some(request)).await;
    assert!(
        wrong.contains("request_id has already been used"),
        "{wrong}"
    );
}
