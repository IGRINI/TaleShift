use super::*;
use std::time::Duration;

#[tokio::test]
async fn architect_cancel_stops_each_provider_and_reuses_the_first_package_on_retry() {
    for kind in ["character", "world", "story"] {
        let tmp = tempfile::tempdir().unwrap();
        let (state, gate) = gated_turn_state(&tmp);
        let mut brief =
            json!({"ruleset_id":"dnd_legacy","message":"Original brief","reasoning_effort":"high"});
        if kind == "story" {
            brief["world_id"] =
                json!(create_world_for_ruleset(&state, "World", "dnd_legacy").await);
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
        let (_, retry) = post(&state, &route, brief).await;
        assert_eq!(architect_result(&retry)[&field], package);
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
