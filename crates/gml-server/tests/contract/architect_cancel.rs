use super::*;
use std::time::Duration;

#[tokio::test]
async fn a_map_only_story_turn_commits_once_and_preserves_a_pin_after_an_external_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    state
        .settings
        .update(json!({"image_enabled":false}).as_object());
    let world = create_world_for_ruleset(&state, "Tidewater", "narrative_v1").await;
    let before = state.world_store.world_version(&world).unwrap();
    let map = state.world_store.world_atlas(&world).unwrap().map;
    let site = map.sites[0].place_id.as_str();
    let spy = install_identity_spy(&mut state);
    let script = |description: &str| {
        let args = json!({"action":"update_site","change":{"place_id":site,"description":description,
            "reason":"The harbor water level was established in the opening."}});
        spy.lock()
            .unwrap()
            .scripted_calls
            .push_back(gml_types::ParsedCall::new(
                "world_map",
                args.as_object().unwrap().clone(),
                "edit",
            ));
    };
    script("The water rises.");
    script("The harbor has flooded.");
    let (_, reply) = post(
        &state,
        "/story-architect/chat",
        json!({
            "world_id":world, "ruleset_id":"narrative_v1","message":"Record the flood."
        }),
    )
    .await;
    let saved = architect_result(&reply);
    let story = saved["story_id"].as_str().unwrap();
    let expected_pin = before + 1;
    assert_eq!(saved["story"]["world_ref"]["version"], expected_pin);
    assert_eq!(
        state.world_store.world_version(&world).unwrap(),
        expected_pin
    );
    let map = state.world_store.world_atlas(&world).unwrap().map;
    assert_eq!(
        map.site(site).unwrap().description,
        "The harbor has flooded."
    );
    let mut other = map.sites[1].clone();
    other.description = "External map fact.".into();
    state
        .world_store
        .edit_atlas(
            &world,
            &map.revision(),
            gml_world::atlas::AtlasEdits {
                sites: vec![other],
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
    script("The harbor water recedes.");
    let (_, reply) = post(
        &state,
        "/story-architect/chat",
        json!({
            "story_id":story,"message":"Record the receding flood."
        }),
    )
    .await;
    assert_eq!(
        architect_result(&reply)["story"]["world_ref"]["version"],
        expected_pin
    );
    assert_eq!(
        state.world_store.world_version(&world).unwrap(),
        expected_pin + 2
    );
}

#[tokio::test]
async fn cancelled_and_conflicting_architect_turns_discard_all_staged_site_edits() {
    for (kind, cancel) in [
        ("story", true),
        ("character", true),
        ("story", false),
        ("character", false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let mut state = mock_state(&tmp);
        state
            .settings
            .update(json!({"image_enabled":false}).as_object());
        let world_id = create_world_for_ruleset(&state, "Tidewater", "narrative_v1").await;
        let before = state.world_store.world_atlas(&world_id).unwrap().map;
        let mut site = before.sites[0].clone();
        let spy = install_identity_spy(&mut state);
        let ready = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        {
            let mut spy = spy.lock().unwrap();
            let args = json!({"action":"update_site","change":{"place_id":site.place_id,
                "description":"Prepared but unconfirmed.","reason":"The story would begin in the flooded town."}});
            spy.scripted_calls.push_back(gml_types::ParsedCall::new(
                "world_map",
                args.as_object().unwrap().clone(),
                "edit",
            ));
            for (i, tile) in before.tiles.iter().take(16).enumerate() {
                let inspect = json!({"action":"inspect","center":tile.hex()});
                spy.scripted_calls.push_back(gml_types::ParsedCall::new(
                    "world_map",
                    inspect.as_object().unwrap().clone(),
                    format!("hex-{i}"),
                ));
            }
            spy.pause_before_reply = Some((ready.clone(), release.clone()));
        }
        let request =
            json!({"world_id":world_id, "ruleset_id":"narrative_v1","message":"Describe the flood."});
        let response = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/{kind}-architect/chat"))
                    .header("content-type", "application/json")
                    .body(Body::from(request.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let mut stream = response.into_body();
        let first = stream.frame().await.unwrap().unwrap().into_data().unwrap();
        let frames = sse_payloads(std::str::from_utf8(&first).unwrap());
        let request_id = frames[0]["request_id"].as_str().unwrap();
        tokio::time::timeout(Duration::from_secs(5), ready.notified())
            .await
            .unwrap();
        assert_eq!(
            state.world_store.world_atlas(&world_id).unwrap().map,
            before
        );
        if cancel {
            assert_eq!(
                post(
                    &state,
                    &format!("/architect/turns/{request_id}/cancel"),
                    json!({})
                )
                .await
                .0,
                StatusCode::OK
            );
        } else {
            site.description = "External verified update.".into();
            state
                .world_store
                .edit_atlas(
                    &world_id,
                    &before.revision(),
                    gml_world::atlas::AtlasEdits {
                        sites: vec![site.clone()],
                        ..Default::default()
                    },
                )
                .unwrap()
                .unwrap();
            release.notify_one();
        }
        let bytes = tokio::time::timeout(Duration::from_secs(5), stream.collect())
            .await
            .unwrap()
            .unwrap()
            .to_bytes();
        let events = sse_payloads(std::str::from_utf8(&bytes).unwrap());
        let since = state.world_store.world_atlas(&world_id).unwrap().map;
        if cancel {
            assert!(events.iter().any(|e| e["kind"] == "architect_cancelled"));
            assert_eq!(since, before);
        } else {
            assert!(
                events.iter().any(|e| e["kind"] == "architect_error"
                    && e["status"] == 409
                    && e.to_string().contains("world map")),
                "{events:?}"
            );
            assert_eq!(since.site(&site.place_id), Some(&site));
        }
    }
}

#[tokio::test]
async fn architect_cancel_stops_each_provider_and_reuses_the_first_package_on_retry() {
    for kind in ["character", "world", "story"] {
        let tmp = tempfile::tempdir().unwrap();
        let (state, gate) = gated_turn_state(&tmp);
        let mut brief =
            json!({"ruleset_id":"narrative_v1","message":"Original brief","reasoning_effort":"high"});
        if kind == "story" {
            brief["world_id"] =
                json!(create_world_for_ruleset(&state, "World", "narrative_v1").await);
        }
        let route = format!("/{kind}-architect/chat");
        let response = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(&route)
                    .header("content-type", "application/json")
                    .body(Body::from(brief.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let mut stream = response.into_body();
        let first = stream.frame().await.unwrap().unwrap().into_data().unwrap();
        let frames = sse_payloads(std::str::from_utf8(&first).unwrap());
        assert_eq!(frames[0]["kind"], "architect_started");
        let id = frames[0]["request_id"].as_str().unwrap();
        tokio::time::timeout(Duration::from_secs(3), gate.started.notified())
            .await
            .unwrap();
        let cancel_path = format!("/architect/turns/{id}/cancel");
        let (status, _) = post(&state, &cancel_path, json!({})).await;
        assert_eq!(status, StatusCode::OK);
        let bytes = tokio::time::timeout(Duration::from_secs(3), stream.collect())
            .await
            .unwrap()
            .unwrap()
            .to_bytes();
        assert!(
            gate.dropped.load(Ordering::SeqCst),
            "{kind} provider still running"
        );
        let frames = sse_payloads(std::str::from_utf8(&bytes).unwrap());
        let cancelled = frames
            .iter()
            .find(|f| f["kind"] == "architect_cancelled")
            .unwrap();
        assert_eq!(cancelled["model_binding"]["reasoning_effort"], "high");
        assert_eq!(cancelled["messages"], json!([]));
        assert_eq!(cancelled["message"], "Original brief");
        assert!(!frames.iter().any(|f| f["kind"] == "architect_done"));
        let field = format!("{kind}_id");
        let package = cancelled[&field].as_str().unwrap();
        let saved = state
            .store
            .get_architect_chat(kind, package)
            .unwrap()
            .unwrap();
        assert_eq!(saved["model_binding"], cancelled["model_binding"]);
        assert_eq!(saved["messages"], json!([]));
        assert_eq!(saved["model_history"], json!([]));
        brief[&field] = json!(package);
        brief["message"] = json!("Corrected brief");
        brief["model_id"] = json!("mock-replacement");
        brief["reasoning_effort"] = json!("low");
        let (_, retry) = post(&state, &route, brief).await;
        assert_eq!(architect_result(&retry)[&field], package);
        {
            let requests = gate.request_settings.lock().unwrap();
            let (model, effort) = requests.last().unwrap();
            assert_eq!(
                (model.as_str(), effort.as_str()),
                ("mock-replacement", "low")
            );
        }
        let (status, _) = post(&state, &cancel_path, json!({})).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let saved = state
            .store
            .get_architect_chat(kind, package)
            .unwrap()
            .unwrap();
        assert_eq!(saved["model_history"][0]["content"], "Corrected brief");
        assert!(!saved["messages"].to_string().contains("Original brief"));
    }
}

#[tokio::test]
async fn cancelling_a_story_turn_keeps_its_new_model_and_effort() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, gate) = gated_turn_state(&tmp);
    gate.gate.store(false, Ordering::SeqCst);
    let world = create_world_for_ruleset(&state, "World", "narrative_v1").await;
    let route = "/story-architect/chat";
    let (_, first) = post(
        &state,
        route,
        json!({"world_id":world,"message":"Write an opening.","model_id":"mock-first","reasoning_effort":"high"}),
    )
    .await;
    let first = architect_result(&first);
    let story = first["story_id"].as_str().unwrap();
    let mut previous = state
        .store
        .get_architect_chat("story", story)
        .unwrap()
        .unwrap();
    previous["cache_session_id"] = json!("first-model-session");
    previous["cache_thread_id"] = json!("first-model-thread");
    state
        .store
        .set_architect_chat("story", story, &previous)
        .unwrap();

    gate.gate.store(true, Ordering::SeqCst);
    let request = json!({"story_id":story,"message":"Revise the opening.",
        "model_id":"mock-replacement","reasoning_effort":"low"});
    let response = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(route)
                .header("content-type", "application/json")
                .body(Body::from(request.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let mut stream = response.into_body();
    let frame = stream.frame().await.unwrap().unwrap().into_data().unwrap();
    let events = sse_payloads(std::str::from_utf8(&frame).unwrap());
    let request_id = events[0]["request_id"].as_str().unwrap();
    tokio::time::timeout(Duration::from_secs(3), gate.started.notified())
        .await
        .unwrap();
    let (status, _) = post(
        &state,
        &format!("/architect/turns/{request_id}/cancel"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let frames = tokio::time::timeout(Duration::from_secs(3), stream.collect())
        .await
        .unwrap()
        .unwrap()
        .to_bytes();
    let cancelled = sse_payloads(std::str::from_utf8(&frames).unwrap())
        .into_iter()
        .find(|event| event["kind"] == "architect_cancelled")
        .unwrap();
    let saved = state
        .store
        .get_architect_chat("story", story)
        .unwrap()
        .unwrap();
    assert_eq!(cancelled["model_binding"]["model_id"], "mock-replacement");
    assert_eq!(cancelled["model_binding"]["reasoning_effort"], "low");
    assert_eq!(saved["model_binding"], cancelled["model_binding"]);
    assert_eq!(saved["messages"], previous["messages"]);
    assert_eq!(saved["model_history"], previous["model_history"]);
    assert!(saved.get("cache_session_id").is_none());
    assert!(saved.get("cache_thread_id").is_none());

    let (_, next) = post(
        &state,
        route,
        json!({"story_id":story,"message":"Continue."}),
    )
    .await;
    assert_eq!(
        architect_result(&next)["model_binding"],
        saved["model_binding"]
    );
    let requests = gate.request_settings.lock().unwrap();
    let (model, effort) = requests.last().unwrap();
    assert_eq!(
        (model.as_str(), effort.as_str()),
        ("mock-replacement", "low")
    );
}
