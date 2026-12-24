use super::*;

#[tokio::test]
async fn speech_diagnostics_only_accept_known_playback_stages() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    for stage in [
        "context", "network", "service", "decode", "playback", "empty",
    ] {
        let response = post(&state, "/tts/playback-error", json!(stage)).await;
        assert_eq!(response.0, StatusCode::NO_CONTENT);
    }
    let response = post(&state, "/tts/playback-error", json!("arbitrary text")).await;
    assert!(response.0.is_client_error());
}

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
#[ignore = "requires setup.cmd -OmniVoiceOnly and a dedicated GM_TTS_CACHE_DIR"]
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
    if model == "omnivoice" {
        let mut acted = npc.clone();
        acted["delivery"] = json!("sigh");
        let sighed = post(&state, "/tts", acted.clone()).await;
        assert_eq!(sighed.0, StatusCode::OK);
        assert_ne!(sighed.1, line.1);
        assert_eq!(post(&state, "/tts", acted.clone()).await, sighed);
        acted["delivery"] = json!("unknown");
        assert_eq!(post(&state, "/tts", acted).await, line);
    }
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
    if model == "omnivoice" {
        let peak = probe.1[44..]
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs())
            .max()
            .unwrap();
        assert!(
            (26025..=26030).contains(&peak),
            "expected -2 dBFS, got {peak}"
        );
    }
    assert_eq!(state.voice_studio.status(), "ready");
    state.voice_studio.unload().await;
    npc["current_appearance"] = json!("Дорожный плащ");
    assert_eq!(post(&state, "/tts", npc).await, line);
    let voices = dir.path().join("connectors/voicestudio/voices");
    let voices = if model == "voxcpm2" {
        voices.join(model)
    } else {
        dir.path().join("connectors/omnivoice/profiles")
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

const NARRATOR: &str = "/tts/voicestudio/narrator";
const NATIVE: &str = "/tts/omnivoice/narrator";

#[tokio::test]
async fn omnivoice_controls_reject_invalid_settings_and_samples_before_inference() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    for style in [
        json!({"speed":0}),
        json!({"emotion":"bad"}),
        json!({"reaction":"sigh"}),
    ] {
        assert_eq!(
            post(&state, "/settings", json!({"omnivoice_style":style}))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    let style = json!({"speed":1.1, "emotion":"calm", "whisper":true});
    let settings = json!({"tts_enabled":false,"tts_provider":"omnivoice","omnivoice_style":style});
    assert_eq!(post(&state, "/settings", settings).await.0, StatusCode::OK);
    let restored = RuntimeSettings::new(&state.config, dir.path().join("settings.json"));
    assert_eq!(restored.get()["omnivoice_style"], style);
    assert_eq!(restored.get()["tts_provider"], "omnivoice");
    let clone = json!({"model":"omnivoice", "action":"clone", "prompt":"Guest",
        "audio_base64":"broken", "transcript":"Hello"});
    assert_eq!(
        post(&state, NATIVE, clone.clone()).await.0,
        StatusCode::CONFLICT
    );
    state
        .settings
        .update(json!({"tts_enabled":true}).as_object());
    assert_eq!(post(&state, NATIVE, clone).await.0, StatusCode::BAD_REQUEST);
    let line =
        json!({"provider":"omnivoice","role":"gm","text":"Hello","style":{"reaction":"unsafe"}});
    assert_eq!(post(&state, "/tts", line).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(state.voice_studio.status(), "idle");
    assert!(!dir.path().join("connectors/omnivoice").exists());
}

#[tokio::test]
#[ignore = "requires setup.cmd -OmniVoiceOnly and an isolated GM_TTS_CACHE_DIR"]
async fn omnivoice_clones_survive_restart_without_reference_audio() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert!(std::env::var_os("GM_TTS_CACHE_DIR").is_some());
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let settings = json!({"tts_enabled":true,"tts_provider":"omnivoice","response_language":"ru"});
    assert_eq!(post(&state, "/settings", settings).await.0, StatusCode::OK);
    let text = "Солнце уже почти зашло за горизонт. Из леса потянуло прохладой.";
    let (status, sample) = post(&state, "/tts/omnivoice/test", json!({"text": text})).await;
    assert_eq!(status, StatusCode::OK);
    let mut clone = json!({"model":"omnivoice", "action":"clone", "prompt":"Guest",
        "audio_base64":STANDARD.encode(&sample), "transcript":text});
    let (status, data) = post(&state, NATIVE, clone.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let history = serde_json::from_slice::<Value>(&data).unwrap();
    let id = history["voices"]["latest"]["id"].as_str().unwrap();
    assert_eq!(history["voices"]["latest"]["cloned"], true);
    let select = json!({"voicestudio_voice":{"model":"omnivoice","id":id}});
    assert_eq!(post(&state, "/settings", select).await.0, StatusCode::OK);
    let path = dir
        .path()
        .join(format!("connectors/omnivoice/profiles/{id}.safetensors"));
    let tokens = std::fs::read(&path).unwrap();
    assert!(tokens.len() < sample.len() / 4);
    assert!(!dir.path().join("connectors/voicestudio/voices").exists());
    clone["role"] = json!("npc");
    clone["chat_id"] = json!("scene");
    clone["npc_id"] = json!("visitor");
    assert_eq!(
        post(&state, "/tts/omnivoice/voice", clone).await.0,
        StatusCode::OK
    );
    assert_eq!(
        post(&state, "/tts/omnivoice/unload", json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(state.voice_studio.status(), "idle");
    let mut line = json!({"provider":"omnivoice","role":"gm","text":"Всё в порядке. Входите.",
        "style":{"speed":0.95,"whisper":true,"emotion":"calm","reaction":"sigh"}});
    let first = post(&state, "/tts", line.clone()).await;
    assert_eq!(first.0, StatusCode::OK);
    assert!(first.1.starts_with(b"RIFF"));
    assert_eq!(post(&state, "/tts", line.clone()).await, first);
    line["style"] = json!({"emotion":"happy"});
    let other = post(&state, "/tts", line).await;
    assert_eq!(other.0, StatusCode::OK);
    assert_ne!(other.1, first.1);
    assert_eq!(tokens, std::fs::read(path).unwrap());
    state.voice_studio.shutdown().await;
}

async fn narrator_voices(state: &AppState) -> Value {
    let (status, body) = get(state, NARRATOR).await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_slice::<Value>(&body).unwrap()["voices"].clone()
}

#[tokio::test]
async fn narrator_history_restores_previous_prompt_and_prunes_only_old_gm_audio() {
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    state.settings.update(
        json!({"tts_enabled":true, "tts_provider":"voicestudio", "tts_gm_prompt":"Original"})
            .as_object(),
    );
    let voices = dir.path().join("connectors/voicestudio/voices");
    std::fs::create_dir_all(&voices).unwrap();
    let initial = narrator_voices(&state).await["current"].clone();
    let id = initial["id"].as_str().unwrap();
    let original = voices.join(format!("{id}.ru.wav"));
    std::fs::write(&original, b"saved original").unwrap();
    let npc = voices.join("npc.ru.wav");
    std::fs::write(&npc, b"npc").unwrap();
    let listen = json!({"action":"listen","model":"omnivoice","id":id});
    assert_eq!(
        post(&state, NARRATOR, listen.clone()).await.1,
        b"saved original"
    );
    assert_eq!(
        post(&state, "/settings", json!({"tts_gm_prompt":"Deep"}))
            .await
            .0,
        StatusCode::OK
    );
    let list = narrator_voices(&state).await;
    assert_eq!(list["previous"], initial);
    let second = list["current"]["id"].as_str().unwrap();
    let second_file = voices.join(format!("{second}.en.wav"));
    std::fs::write(&second_file, b"deep").unwrap();
    let rollback = json!({"voicestudio_voice":{"model":"omnivoice","id":id}});
    assert_eq!(
        post(&state, "/settings", rollback.clone()).await.0,
        StatusCode::OK
    );
    assert_eq!(state.settings.get()["tts_gm_prompt"], "Original");
    assert_eq!(narrator_voices(&state).await["previous"]["id"], second);
    assert_eq!(
        post(&state, "/settings", json!({"tts_gm_prompt":"Light"}))
            .await
            .0,
        StatusCode::OK
    );
    assert!(!second_file.exists());
    assert!(original.is_file());
    assert!(npc.is_file());
    assert_eq!(
        post(&state, "/settings", json!({"tts_gm_prompt":"Soft"}))
            .await
            .0,
        StatusCode::OK
    );
    assert!(!original.exists());
    assert_eq!(
        post(&state, "/settings", rollback).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(post(&state, NARRATOR, listen).await.0, StatusCode::CONFLICT);
    assert_eq!(
        post(
            &state,
            NARRATOR,
            json!({"action":"listen","model":"omnivoice","id":"../npc"})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(state.settings.get()["tts_gm_prompt"], "Soft");
    let restored = RuntimeSettings::new(&state.config, dir.path().join("settings.json"));
    assert_eq!(
        restored.get()["voicestudio_narrators"]["omnivoice"]["previous"]["prompt"],
        "Light"
    );
}

#[tokio::test]
#[ignore = "requires installed VoiceStudio models and an isolated GM_TTS_CACHE_DIR"]
async fn narrator_regeneration_with_real_audio() {
    assert!(std::env::var_os("GM_TTS_CACHE_DIR").is_some());
    let dir = tempfile::tempdir().unwrap();
    let state = mock_state(&dir);
    let model = std::env::var("TEST_STUDIO_MODEL").unwrap_or_else(|_| "omnivoice".into());
    let prompt = "Mature male narrator with a warm baritone";
    let setup = json!({"tts_enabled":true,"tts_provider":"voicestudio","voicestudio_model":model,"tts_gm_prompt":prompt,"response_language":"ru"});
    assert_eq!(post(&state, "/settings", setup).await.0, StatusCode::OK);
    let original = narrator_voices(&state).await["current"].clone();
    let mut ids = Vec::new();
    let mut samples = Vec::new();
    for _ in 0..3 {
        let response = post(
            &state,
            NARRATOR,
            json!({"action":"generate","model":model,"prompt":prompt}),
        )
        .await;
        assert_eq!(response.0, StatusCode::OK);
        let list = narrator_voices(&state).await;
        assert_eq!(list["current"], original);
        let id = list["latest"]["id"].clone();
        assert!(!ids.contains(&id));
        let sample = post(
            &state,
            NARRATOR,
            json!({"action":"listen","model":model,"id":id}),
        )
        .await;
        assert_eq!(sample.0, StatusCode::OK);
        assert!(sample.1.starts_with(b"RIFF"));
        assert!(!samples.contains(&sample.1));
        samples.push(sample.1);
        ids.push(id);
    }
    let dir = if model == "voxcpm2" {
        dir.path()
            .join("connectors/voicestudio/voices")
            .join(&model)
    } else {
        dir.path().join("connectors/omnivoice/profiles")
    };
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    let list = narrator_voices(&state).await;
    assert_eq!(list["older"]["id"], ids[1]);
    let select = |id: &Value| json!({"voicestudio_voice":{"id":id,"model":model}});
    assert_eq!(
        post(&state, "/settings", select(&ids[0])).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(&state, "/settings", select(&ids[1])).await.0,
        StatusCode::OK
    );
    assert_eq!(narrator_voices(&state).await["current"]["id"], ids[1]);
    assert_eq!(
        post(&state, "/tts/voicestudio/test", json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 2);
    assert_eq!(
        post(&state, "/settings", select(&original["id"])).await.0,
        StatusCode::OK
    );
    assert_eq!(narrator_voices(&state).await["current"], original);
}
