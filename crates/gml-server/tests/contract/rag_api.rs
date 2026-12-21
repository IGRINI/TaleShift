use super::*;

async fn update_key(state: &AppState, body: Value) -> (StatusCode, Value) {
    let resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/rag/openai/key")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn rag_settings_accept_only_allowed_models_and_keep_credentials_out_of_responses() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let status = || async {
        let (_, bytes) = get(&state, "/rag/openai/key").await;
        serde_json::from_slice::<Value>(&bytes).unwrap()
    };
    assert_eq!(
        post(&state, "/settings", json!({"rag_openai_model":"bogus"}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(&state, "/settings", json!({"rag_provider":"bogus"}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let enable = json!({"rag_provider":"openai", "rag_openai_model":"text-embedding-3-large"});
    let environment = status().await["source"] == "environment";
    if !environment {
        assert_eq!(
            post(&state, "/settings", enable.clone()).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            update_key(&state, json!({"action":"save","api_key":"bad key"}))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        let (_, body) =
            update_key(&state, json!({"action":"save","api_key":"rag-test-only"})).await;
        assert_eq!(body, json!({"ok":true,"source":"file"}));
        assert_eq!(status().await, body);
    }
    let (code, body) = post(&state, "/settings", enable).await;
    assert_eq!(code, StatusCode::OK);
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["settings"]["rag_provider"], "openai");
    assert_eq!(
        body["settings"]["rag_openai_model"],
        "text-embedding-3-large"
    );
    assert!(!body.to_string().contains("rag-test-only"));
    assert!(!state.settings.local_rag_enabled());
    let (_, bytes) = get(&state, "/sidecar/status").await;
    let health: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(health["components"]["embedder"]["provider"], "openai");
    assert_eq!(health["components"]["embedder"]["up"], true);
    assert_eq!(health["components"]["reranker"]["enabled"], false);
    assert!(!health.to_string().contains("rag-test-only"));
    let (code, _) = update_key(&state, json!({"action":"remove"})).await;
    if environment {
        assert_eq!(code, StatusCode::BAD_REQUEST);
    } else {
        assert_eq!(code, StatusCode::OK);
        assert_eq!(status().await["source"], "missing");
    }
}
