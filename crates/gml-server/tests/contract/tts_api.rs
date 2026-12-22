use super::*;

#[tokio::test]
async fn voicestudio_runtime_is_validated_and_only_editable_locally() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    for (peer, origin, path, expected) in [
        (
            "192.168.3.8:1234",
            "http://localhost",
            "",
            StatusCode::FORBIDDEN,
        ),
        (
            "127.0.0.1:1234",
            "https://example.org",
            "",
            StatusCode::FORBIDDEN,
        ),
        (
            "127.0.0.1:1234",
            "http://localhost",
            "relative",
            StatusCode::BAD_REQUEST,
        ),
        ("127.0.0.1:1234", "http://localhost", "", StatusCode::OK),
    ] {
        let response = build_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/settings")
                    .extension(axum::extract::ConnectInfo(
                        peer.parse::<std::net::SocketAddr>().unwrap(),
                    ))
                    .header("host", "localhost")
                    .header("origin", origin)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"settings":{"voicestudio_runtime":path}}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        assert_eq!(state.settings.get()["voicestudio_runtime"], "");
    }
}

#[tokio::test]
async fn voicestudio_model_selection_checks_installation_and_rejects_unknown_ids() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    assert_eq!(state.settings.get()["voicestudio_model"], "omnivoice");
    let (_, bytes) = get(&state, "/sidecar/status").await;
    let health: Value = serde_json::from_slice(&bytes).unwrap();
    let models = &health["components"]["tts"]["voicestudio_models"];
    assert_eq!(models[0]["id"], "omnivoice");
    assert_eq!(models[1]["id"], "voxcpm2");
    let bad = post(&state, "/settings", json!({"voicestudio_model":"other"})).await;
    assert_eq!(bad.0, StatusCode::BAD_REQUEST);
    let response = post(
        &state,
        "/settings",
        json!({
            "tts_enabled":true, "tts_provider":"voicestudio", "voicestudio_model":"voxcpm2"
        }),
    )
    .await;
    if models[1]["available"] == true {
        assert_eq!(response.0, StatusCode::OK);
        let (_, bytes) = get(&state, "/sidecar/status").await;
        let health: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(health["components"]["tts"]["model"], "VoxCPM2");
        assert_eq!(state.settings.get()["voicestudio_model"], "voxcpm2");
    } else {
        assert_eq!(response.0, StatusCode::BAD_REQUEST);
        assert_eq!(state.settings.get()["voicestudio_model"], "omnivoice");
    }
}

#[tokio::test]
async fn voicestudio_requests_require_the_selected_provider() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let request = json!({"provider":"voicestudio","role":"gm","text":"Hello"});
    for path in ["/tts", "/tts/voicestudio/voice", "/tts/voicestudio/test"] {
        assert_eq!(
            post(&state, path, request.clone()).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    let (status, _) = post(
        &state,
        "/settings",
        json!({"tts_enabled":true, "tts_provider":"voicestudio"}),
    )
    .await;
    if gml_audio::voice_studio::Model::OmniVoice
        .project("")
        .is_none()
    {
        assert_eq!(status, StatusCode::BAD_REQUEST);
        return;
    }
    assert_eq!(status, StatusCode::OK);
    assert!(!state.settings.local_tts_enabled(None));
    assert_eq!(state.settings.get()["tts_provider"], "voicestudio");
    let (_, bytes) = get(&state, "/sidecar/status").await;
    let health: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(health["components"]["tts"]["model"], "OmniVoice");
    assert_eq!(health["components"]["tts"]["up"], false);
    assert_eq!(health["components"]["tts"]["voicestudio_state"], "idle");
    let cloud = json!({"provider":"openai","role":"gm","text":"Hello"});
    assert_eq!(
        post(&state, "/tts", cloud).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
#[ignore = "requires an installed VoiceStudio runtime, local OmniVoice weights and a dedicated GM_TTS_CACHE_DIR"]
async fn voicestudio_local_synthesis() {
    check_local_synthesis("omnivoice", 24000).await;
}

#[tokio::test]
#[ignore = "requires installed VoxCPM2 and a dedicated GM_TTS_CACHE_DIR"]
async fn voicestudio_voxcpm2_synthesis() {
    check_local_synthesis("voxcpm2", 48000).await;
}

async fn check_local_synthesis(model: &str, rate: u32) {
    assert!(std::env::var_os("GM_TTS_CACHE_DIR").is_some());
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let (status, _) = post(
        &state,
        "/settings",
        json!({
            "tts_enabled":true, "tts_provider":"voicestudio", "response_language":"ru", "voicestudio_model":model
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut npc = json!({"provider":"voicestudio","role":"npc","npc_id":"guard","chat_id":"demo",
        "pronouns":"Женский","physical_type":"Молодая женщина со звонким голосом","text":"Вы уже слышали эту историю?"});
    let gm = json!({"provider":"voicestudio","role":"gm","text":"Ветер стихает. На реке опускается туман."});
    let (prepare, line) = tokio::join!(
        post(&state, "/tts/voicestudio/voice", npc.clone()),
        post(&state, "/tts", npc.clone())
    );
    assert_eq!(prepare.0, StatusCode::OK);
    assert_eq!(line.0, StatusCode::OK);
    assert!(line.1.len() > 2000);
    let narration = post(&state, "/tts", gm).await;
    assert_eq!(narration.0, StatusCode::OK);
    assert!(narration.1.len() > 2000);
    assert_eq!(state.voice_studio.status(), "ready");
    state.voice_studio.unload().await;
    assert_eq!(state.voice_studio.status(), "idle");
    let probe = post(&state, "/tts/voicestudio/test", json!({})).await;
    assert_eq!(probe.0, StatusCode::OK);
    assert!(probe.1.starts_with(b"RIFF"));
    assert_eq!(probe.1[24..28], rate.to_le_bytes());
    assert_eq!(state.voice_studio.status(), "ready");
    state.voice_studio.unload().await;
    npc["current_appearance"] = json!("Дорожный плащ");
    assert_eq!(post(&state, "/tts", npc).await, line);
    let voices = dir.path().join("connectors/voicestudio/voices");
    let voices = if model == "voxcpm2" {
        voices.join(model)
    } else {
        voices
    };
    assert_eq!(std::fs::read_dir(voices).unwrap().count(), 2);
}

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
