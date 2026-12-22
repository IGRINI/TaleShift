use std::{fs, io, path::PathBuf};

use crate::role_tts;
use axum::{
    body::{Body, Bytes},
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use futures::StreamExt;
use gml_audio::{
    live::{self, Voice},
    tts,
};
use gml_config::{api_key::ApiKey, SettingsMap};
use gml_llm::image_api::KeySource;
use gml_prompts::{render_prompt, PromptId};
use serde_json::{json, Map, Value};

use crate::{
    json_response, ok_json, parse_body, tts_clip_response, visuals::api_key::KeyUpdate, AppState,
};

fn directory(state: &AppState) -> PathBuf {
    state
        .settings
        .settings_path()
        .with_file_name("connectors")
        .join("openai-tts")
}

fn key(state: &AppState) -> ApiKey {
    ApiKey::new(
        directory(state).join("auth.json"),
        std::env::var("OPENAI_API_KEY").ok(),
    )
}

pub(crate) fn available(state: &AppState) -> bool {
    key(state).source() != KeySource::Missing
}

pub(crate) async fn status(State(state): State<AppState>) -> Response {
    ok_json(&json!({"ok":true, "source":key(&state).source()}))
}

pub(crate) async fn update(State(state): State<AppState>, body: Bytes) -> Response {
    let invalid = || {
        json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok":false,"error":"Cannot update OpenAI TTS API key"}),
        )
    };
    let Ok(action) = serde_json::from_slice::<KeyUpdate>(&body) else {
        return invalid();
    };
    let value = match &action {
        KeyUpdate::Save { api_key } => Some(api_key.as_str()),
        KeyUpdate::Remove => None,
    };
    let store = key(&state);
    if store.set(value).is_err() {
        return invalid();
    }
    ok_json(&json!({"ok":true, "source":store.source()}))
}

fn unavailable() -> Response {
    json_response(
        StatusCode::SERVICE_UNAVAILABLE,
        &json!({"ok":false,"code":"tts_unavailable"}),
    )
}

async fn resolve(
    state: &AppState,
    data: &Map<String, Value>,
    settings: &SettingsMap,
    api_key: &str,
) -> Option<Voice> {
    let role_tts::Speaker {
        id,
        name,
        description,
    } = role_tts::identity(data, settings)?;
    let dir = directory(state).join("voices");
    let path = dir.join(format!("{id}.json"));
    let lock = state.resource_lock(format!("tts-voice:{id}"));
    let _guard = lock.lock().await;
    match fs::read(&path) {
        Ok(bytes) => return serde_json::from_slice(&bytes).ok(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    fs::create_dir_all(&dir).ok()?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir).ok()?;
    let prompt = if role_tts::narrator(data) {
        description
    } else {
        render_prompt(PromptId::TtsCharacter, json!({"description":description})).ok()?
    };
    let prompt = prompt.chars().take(2000).collect();
    let voice = live::create_voice(&state.http, api_key, &name, prompt)
        .await
        .ok()?;
    serde_json::to_writer(&mut tmp, &voice).ok()?;
    tmp.as_file().sync_all().ok()?;
    tmp.persist(&path).ok()?;
    Some(voice)
}

fn credentials(state: &AppState, settings: &SettingsMap) -> Option<String> {
    if settings["tts_provider"] == "openai" && state.settings.tts_enabled(Some(settings)) {
        key(state).get()
    } else {
        None
    }
}

pub(crate) async fn prepare(State(state): State<AppState>, body: Bytes) -> Response {
    let settings = state.settings.get();
    let Some(api_key) = credentials(&state, &settings) else {
        return unavailable();
    };
    if resolve(&state, &parse_body(&body), &settings, &api_key)
        .await
        .is_some()
    {
        ok_json(&json!({"ok":true}))
    } else {
        unavailable()
    }
}

pub(crate) async fn speech(state: &AppState, data: &Map<String, Value>, text: String) -> Response {
    let settings = state.settings.get();
    let Some(api_key) = credentials(state, &settings) else {
        return unavailable();
    };
    let Some(voice) = resolve(state, data, &settings, &api_key).await else {
        return unavailable();
    };
    let language = state.settings.response_language(Some(&settings));
    let narrator = role_tts::narrator(data);
    let delivery = if narrator { ":narrator-v2" } else { "" };
    let cache_id = format!("{}:{}:{}{}", live::MODEL, voice.id, language, delivery);
    let dir = tts::cache_dir();
    let fmt = tts::tts_format();
    let guard = state
        .resource_lock(format!("tts-clip:{}", tts::cache_key(&cache_id, &text)))
        .lock_owned()
        .await;
    if let Some(clip) = tts::cache_lookup(&dir, &cache_id, &text, fmt) {
        return tts_clip_response(clip.bytes, clip.content_type, live::MODEL);
    }
    let Ok(stream) = live::speak(&api_key, &voice, &language, &text, narrator).await else {
        return unavailable();
    };
    let audio = async_stream::stream! {
        let _guard = guard;
        let mut pcm = Vec::new();
        futures::pin_mut!(stream);
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) => {
                    pcm.extend_from_slice(&bytes);
                    yield Ok::<Bytes, io::Error>(bytes);
                }
                Err(error) => {
                    yield Err(error);
                    return;
                }
            }
        }
        tts::finalize_stream_cache(&dir, &cache_id, &text, &pcm, live::RATE, fmt).await;
    };
    (
        [
            (header::CONTENT_TYPE.as_str(), "audio/pcm"),
            ("x-sample-rate", "24000"),
            ("x-tts-voice", live::MODEL),
            (header::CACHE_CONTROL.as_str(), "no-store"),
        ],
        Body::from_stream(audio),
    )
        .into_response()
}
