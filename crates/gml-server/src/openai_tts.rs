use std::{fs, io, path::PathBuf};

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
use sha2::{Digest, Sha256};

use crate::{
    body_str, json_response, ok_json, parse_body, tts_clip_response, visuals::api_key::KeyUpdate,
    AppState,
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

pub(crate) fn validate(state: &AppState, patch: &Map<String, Value>) -> Result<(), &'static str> {
    if let Some(provider) = patch.get("tts_provider") {
        if !matches!(provider.as_str(), Some("local" | "openai")) {
            return Err("Unsupported speech provider");
        }
    }
    if patch.contains_key("tts_enabled") || patch.contains_key("tts_provider") {
        let current = state.settings.get();
        let provider = patch
            .get("tts_provider")
            .unwrap_or(&current["tts_provider"]);
        let enabled = patch.get("tts_enabled").unwrap_or(&current["tts_enabled"]);
        if provider == "openai" && enabled == true && !available(state) {
            return Err("OpenAI TTS API key required");
        }
    }
    Ok(())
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

fn identity(data: &Map<String, Value>, settings: &SettingsMap) -> Option<(String, String, String)> {
    let (identity, name, prompt) = match body_str(data, "role").as_str() {
        "gm" => {
            let prompt = settings["tts_gm_prompt"].as_str()?.to_owned();
            (json!(["gm", prompt]), "TaleShift GM".to_owned(), prompt)
        }
        "npc" => {
            let chat = body_str(data, "chat_id");
            let id = body_str(data, "npc_id");
            if chat.is_empty() || id.is_empty() {
                return None;
            }
            let name = body_str(data, "name");
            let description = [
                "name",
                "pronouns",
                "character_role",
                "physical_type",
                "distinctive_features",
                "current_appearance",
            ]
            .iter()
            .map(|field| body_str(data, field))
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(". ");
            let prompt =
                render_prompt(PromptId::TtsCharacter, json!({"description":description})).ok()?;
            (
                json!(["npc", chat, id]),
                format!("TaleShift NPC {name}"),
                prompt,
            )
        }
        _ => return None,
    };
    let digest = format!("{:x}", Sha256::digest(identity.to_string()));
    Some((
        digest,
        name.chars().take(256).collect(),
        prompt.chars().take(2000).collect(),
    ))
}

async fn resolve(
    state: &AppState,
    data: &Map<String, Value>,
    settings: &SettingsMap,
    api_key: &str,
) -> Option<Voice> {
    let (id, name, prompt) = identity(data, settings)?;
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
    let narrator = data.get("role").and_then(Value::as_str).map(str::trim) == Some("gm");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn casting_is_stable_across_appearance_changes_but_scoped_by_chat_and_npc() {
        let settings = SettingsMap::new();
        let mut data = json!({"role":"npc","npc_id":"a","chat_id":"1","name":"Aria","current_appearance":"red cloak"});
        let cast = |data: &Value| identity(data.as_object().unwrap(), &settings).unwrap();
        let original = cast(&data);
        assert!(original.2.contains("red cloak"));
        data["current_appearance"] = json!("blue cloak");
        assert_eq!(original.0, cast(&data).0);
        data["npc_id"] = json!("b");
        assert_ne!(original.0, cast(&data).0);
        data["npc_id"] = json!("a");
        data["chat_id"] = json!("2");
        assert_ne!(original.0, cast(&data).0);
    }

    #[test]
    fn changing_the_narrator_prompt_selects_a_different_voice() {
        let data = json!({"role":"gm"});
        let cast = |prompt: &str| {
            identity(
                data.as_object().unwrap(),
                &SettingsMap::from([("tts_gm_prompt".to_owned(), json!(prompt))]),
            )
            .unwrap()
        };
        assert_ne!(cast("warm baritone").0, cast("bright tenor").0);
    }
}
