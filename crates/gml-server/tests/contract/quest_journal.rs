use super::*;
use gml_types::ParsedCall;

async fn get_json(state: &AppState, path: &str) -> Value {
    let (status, body) = get(state, path).await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_slice(&body).unwrap()
}

fn queue_quest(spy: &Arc<std::sync::Mutex<IdentitySpyState>>, args: Value) {
    spy.lock()
        .unwrap()
        .scripted_calls
        .push_back(ParsedCall::new(
            "quest",
            args.as_object().unwrap().clone(),
            args["op"].as_str().unwrap(),
        ));
}

#[tokio::test]
async fn a_failed_acceptance_can_be_retried_without_changing_the_offer() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = fail_first_turn_state(&tmp);
    let chat = state.store.get_active("shared").unwrap();
    let mut runtime = state.store.load_chat("shared", &chat).unwrap();
    runtime
        .session
        .world
        .offer_quest(&json!({
            "id":"lost_parcel","title":"Lost parcel","giver":"Courier",
            "description":"Recover the parcel from the old mill.",
            "destination":"Old mill","difficulty":"easy","reward":"2 silver coins",
            "objectives":["Recover the parcel."]
        }))
        .unwrap();
    state.store.save_owned(runtime).unwrap();
    let command = r#"/quest {"op":"accept","id":"lost_parcel","label":"I'll take the job."}"#;
    let (_, failed) = post_turn_request(&state, command, Some("take-parcel")).await;
    let frames = sse_payloads(&failed);
    assert_eq!(frames.last().unwrap()["ok"], false);
    assert_eq!(frames.last().unwrap()["retryable"], true);
    assert!(frames.iter().any(|e| e["kind"] == "state_sync"
        && e.pointer("/data/state/quests/0/status") == Some(&json!("active"))));
    assert_eq!(
        get_json(&state, "/state").await["quests"][0]["status"],
        "offered"
    );
    let (_, retry) = post_turn_request(&state, command, Some("take-parcel")).await;
    assert_successful_done(&retry);
    assert_eq!(
        get_json(&state, "/state").await["quests"][0]["status"],
        "active"
    );
}

#[tokio::test]
async fn journal_abandonment_is_saved_and_replayed_as_a_player_decision() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    queue_quest(
        &spy,
        json!({
            "op":"offer","id":"parcel","title":"Lost parcel","giver":"Courier",
            "description":"Recover the parcel from the old mill.",
            "destination":"Old mill","difficulty":"easy","reward":"2 silver coins",
            "objectives":["Recover the parcel."]
        }),
    );
    let (_, offered) = post_turn_request(&state, "Any work?", Some("ask")).await;
    assert_successful_done(&offered);
    let command = r#"/quest {"op":"abandon","id":"parcel","label":"I decline the job."}"#;
    let (_, response) = post_turn_request(&state, command, Some("decline")).await;
    assert_successful_done(&response);
    let frames = sse_payloads(&response);
    assert!(frames
        .iter()
        .any(|e| e["kind"] == "player" && e["data"] == "I decline the job."));
    assert!(frames.iter().any(|e| e["kind"] == "state_sync"
        && e.pointer("/data/state/quests/0/status") == Some(&json!("abandoned"))));
    let (_, replay) = post_turn_request(&state, command, Some("decline")).await;
    assert_eq!(sse_payloads(&replay).last().unwrap()["replayed"], true);
    let chat = state.store.get_active("shared").unwrap();
    let saved = state.store.load_chat("shared", &chat).unwrap();
    assert_eq!(
        saved.session.world.player_quests()[0]["status"],
        "abandoned"
    );
    assert!(saved
        .session
        .gm_messages
        .iter()
        .any(|message| message["content"]
            .as_str()
            .is_some_and(|text| text.starts_with("Abandoned quest: "))));
}

#[tokio::test]
async fn offered_jobs_can_be_accepted_and_paid_once_in_each_ruleset() {
    for (ruleset, story, giver) in [
        ("dnd_legacy", "turnvale-murder", "Adventurers’ Guild"),
        ("narrative_v1", "narrative-ferry", "Ferrymaster"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let mut state = mock_state(&tmp);
        let spy = install_identity_spy(&mut state);
        let (status, bytes) = post(
            &state,
            "/chats",
            json!({"ruleset_id":ruleset,"story_id":story,"activate":true}),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        let start: Value = serde_json::from_slice(&bytes).unwrap();
        let public = &start["state"];
        assert_eq!(public["quests"], json!([]));
        let chat = start["chat"]["id"].as_str().unwrap();
        let reward = "12 silver coins";
        queue_quest(
            &spy,
            json!({
                "op":"offer","id":"delivery","title":"The missing dispatch","giver":giver,
                "description":"Deliver the missing dispatch to the pilot.",
                "destination":public["scene"]["title"],"destination_id":public["scene"]["location_id"],
                "difficulty":"easy","reward":reward,"objectives":["Deliver the dispatch."]
            }),
        );
        let (_, offered) = post_turn_request(&state, "Is there any work?", Some("ask-work")).await;
        assert_successful_done(&offered);
        let frames = sse_payloads(&offered);
        assert!(
            frames.iter().any(|e| e["kind"] == "state_sync"
                && e.pointer("/data/state/quests/0/status") == Some(&json!("offered"))),
            "{ruleset}: {offered}"
        );
        let public = get_json(&state, "/state").await;
        assert_eq!(public["quests"][0]["giver"], giver);
        assert_eq!(public["quests"][0]["reward_coins"]["silver"], 12);

        let accept =
            r#"/quest {"op":"accept","id":"delivery","label":"I accept the dispatch job."}"#;
        let (_, accepted) = post_turn_request(&state, accept, Some("take-work")).await;
        assert_successful_done(&accepted);
        let accepted_frames = sse_payloads(&accepted);
        assert!(accepted_frames
            .iter()
            .any(|e| e["kind"] == "player" && e["data"] == "I accept the dispatch job."));
        assert!(accepted_frames.iter().any(|e| e["kind"] == "state_sync"
            && e.pointer("/data/state/quests/0/status") == Some(&json!("active"))));
        let accepted = get_json(&state, "/state").await;
        assert_eq!(accepted["quests"][0]["status"], "active");
        assert_eq!(accepted["quests"][0]["arrived"], true);
        let (_, replay) = post_turn_request(&state, accept, Some("take-work")).await;
        assert_eq!(sse_payloads(&replay).last().unwrap()["replayed"], true);

        queue_quest(
            &spy,
            json!({"op":"advance","id":"delivery","objective_index":0}),
        );
        queue_quest(&spy, json!({"op":"complete","id":"delivery"}));
        let deliver = "I hand over the dispatch and collect my pay.";
        let (_, finished) = post_turn_request(&state, deliver, Some("deliver")).await;
        assert_successful_done(&finished);
        let (_, replay) = post_turn_request(&state, deliver, Some("deliver")).await;
        assert_eq!(sse_payloads(&replay).last().unwrap()["replayed"], true);
        let public = get_json(&state, "/state").await;
        assert_eq!(
            public["quests"][0]["status"], "completed",
            "{ruleset}: {finished}"
        );
        assert_eq!(public["quests"][0]["objectives"][0]["done"], true);
        let saved = state.store.load_chat("shared", chat).unwrap();
        assert_eq!(saved.session.world.player_quests(), public["quests"]);
        assert_eq!(json!(saved.session.world.player_character.wallet)["silver"], 12);
        assert_eq!(
            get_json(&state, "/export").await["world"]["quests"],
            public["quests"]
        );

        let (status, bytes) = post(
            &state,
            "/turn",
            json!({
                "chat_id":chat, "text":"I keep the dispatch for now.","request_id":"alternate",
                "history":{"kind":"branch","turn":3}
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let branch = assert_successful_done(&String::from_utf8(bytes).unwrap());
        let alternate = state
            .store
            .load_chat("shared", branch["chat_id"].as_str().unwrap())
            .unwrap();
        assert_eq!(
            alternate.session.world.player_quests()[0]["status"],
            "active"
        );
        assert!(alternate.session.world.player_character.wallet.is_empty());

        let retake_input = json!({
            "chat_id":chat, "text":"I accept the dispatch job.", "request_id":"retake",
            "history":{"kind":"branch","turn":2}
        });
        let (_, bytes) = post(&state, "/turn", retake_input.clone()).await;
        let retake = assert_successful_done(&String::from_utf8(bytes).unwrap());
        let retaken = state
            .store
            .load_chat("shared", retake["chat_id"].as_str().unwrap())
            .unwrap();
        assert_eq!(retaken.session.world.player_quests()[0]["status"], "active");
        let (_, bytes) = post(&state, "/turn", retake_input).await;
        let frames = sse_payloads(&String::from_utf8(bytes).unwrap());
        assert_eq!(frames.last().unwrap()["replayed"], true);
    }
}
