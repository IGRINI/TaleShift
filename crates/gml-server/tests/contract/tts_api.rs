use super::*;

#[tokio::test]
async fn role_speech_is_opt_in_and_does_not_depend_on_the_local_sidecar() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let voice = json!({"provider":"openai","role":"gm","text":"Hello"});
    assert_eq!(
        post(&state, "/tts", voice.clone()).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        post(&state, "/tts/openai/voice", voice.clone()).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let (_, bytes) = get(&state, "/tts/openai/key").await;
    let source = serde_json::from_slice::<Value>(&bytes).unwrap();
    let settings =
        json!({"tts_enabled":true, "tts_provider":"openai", "tts_gm_prompt":"  Calm baritone  "});
    if source["source"] != "environment" {
        assert_eq!(
            post(&state, "/settings", settings.clone()).await.0,
            StatusCode::BAD_REQUEST
        );
        let response = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/tts/openai/key")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"action":"save","api_key":"tts-test-only"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"ok":true,"source":"file"})
        );
    }
    let (status, bytes) = post(&state, "/settings", settings).await;
    assert_eq!(status, StatusCode::OK);
    let data: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(data["settings"]["tts_gm_prompt"], "Calm baritone");
    assert!(!data.to_string().contains("tts-test-only"));
    assert!(!state.settings.local_tts_enabled(None));
    let (_, bytes) = get(&state, "/sidecar/status").await;
    let health: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(health["components"]["tts"]["model"], "gpt-live-1.2");
    assert_eq!(health["components"]["tts"]["up"], true);
    assert_eq!(
        post(&state, "/settings", json!({"tts_enabled":false}))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        post(&state, "/tts", voice).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}
