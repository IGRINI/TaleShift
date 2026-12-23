use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};

use axum::{body::Bytes, extract::State, http::StatusCode, response::Response};
use gml_audio::{
    tts,
    voice_studio::{Delivery, Model, Target, Voice},
};
use gml_config::SettingsMap;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{body_str, json_response, ok_json, parse_body, role_tts, tts_clip_response, AppState};

pub(crate) mod narrator;

const SAMPLES: [(&str, &str); 2] = [
    ("ru", "На краю леса стоял старый дом. В окне горел свет, и ветер тихо шевелил ветви у крыльца."),
    ("en", "There was an old house at the edge of the forest. A light shone in the window, and the wind stirred the branches by the door."),
];

pub(crate) fn runtime(settings: &SettingsMap) -> &str {
    settings["voicestudio_runtime"].as_str().unwrap_or_default()
}

pub(crate) fn model(settings: &SettingsMap) -> Model {
    settings["voicestudio_model"]
        .as_str()
        .and_then(Model::from_id)
        .unwrap_or_default()
}

fn target(settings: &SettingsMap) -> Target<'_> {
    Target {
        runtime: runtime(settings),
        model: model(settings),
    }
}

pub(crate) fn project(settings: &SettingsMap) -> Option<PathBuf> {
    model(settings).project(runtime(settings))
}

pub(crate) fn models(settings: &SettingsMap) -> Value {
    Value::Array([Model::OmniVoice, Model::VoxCpm2].into_iter().map(|m| json!({
        "id": m.id(), "name": m.name(), "available": m.project(runtime(settings)).is_some()
    })).collect())
}

fn voice_dir(root: PathBuf, model: Model) -> PathBuf {
    let dir = root.join("voicestudio/voices");
    match model {
        Model::OmniVoice => dir,
        Model::VoxCpm2 => dir.join(model.id()),
    }
}

pub(crate) fn local_editor(
    peer: Option<std::net::SocketAddr>,
    headers: &axum::http::HeaderMap,
) -> bool {
    if !peer.is_some_and(|p| p.ip().is_loopback())
        || ["forwarded", "x-forwarded-for", "x-forwarded-host"]
            .iter()
            .any(|key| headers.contains_key(*key))
    {
        return false;
    }
    let Some(host) = headers.get("host").and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    matches!(authority.host(), "127.0.0.1" | "localhost" | "[::1]")
        && headers.get("origin").is_none_or(|value| {
            value == &format!("http://{host}") || value == &format!("https://{host}")
        })
}

struct Profile {
    wav: PathBuf,
    transcript: &'static str,
    fingerprint: String,
}

fn gender(text: &str) -> Option<&'static str> {
    for word in text.split(|c: char| !c.is_alphabetic()) {
        match word {
            "f" | "female" | "she" | "woman" | "girl" | "ж" | "она" | "старуха" | "девочка" => {
                return Some("female")
            }
            "m" | "male" | "he" | "man" | "boy" | "м" | "он" | "старик" | "юноша" | "парень" => {
                return Some("male")
            }
            _ if word.starts_with("жен") || word.starts_with("девуш") => {
                return Some("female")
            }
            _ if word.starts_with("муж") || word.starts_with("мальчик") => {
                return Some("male")
            }
            _ => {}
        }
    }
    None
}

fn design_tags(pronouns: &str, description: &str) -> String {
    let text = description.to_lowercase().replace('ё', "е");
    let contains = |keywords: &[&str]| keywords.iter().any(|key| text.contains(key));
    let mut tags = Vec::new();
    if let Some(tag) = gender(&pronouns.to_lowercase()).or_else(|| gender(&text)) {
        tags.push(tag);
    }
    if contains(&[
        "elderly",
        "old man",
        "old woman",
        "пожил",
        "старик",
        "старух",
        "преклонн",
        "седовлас",
    ]) {
        tags.push("elderly");
    } else if contains(&[
        "middle-aged",
        "middle aged",
        "mature",
        "зрел",
        "средних лет",
        "среднего возраста",
    ]) {
        tags.push("middle-aged");
    } else if contains(&[
        "young",
        "youthful",
        "молод",
        "юнош",
        "девуш",
        "юная",
        "юный",
    ]) {
        tags.push("young adult");
    }
    if contains(&["very low", "very deep", "очень низк", "басовит"]) {
        tags.push("very low pitch");
    } else if contains(&["very high", "очень высок", "пискляв"]) {
        tags.push("very high pitch");
    } else if contains(&[
        "low pitch",
        "low voice",
        "deep",
        "baritone",
        "bass",
        "баритон",
        "бас",
        "низкий голос",
        "низкий мужской",
        "низкий женский",
        "голос низк",
        "низким голос",
        "низкий тембр",
        "глубокий голос",
        "хрипл",
        "массивн",
        "кряжист",
    ]) {
        tags.push("low pitch");
    } else if contains(&[
        "high pitch",
        "high voice",
        "soprano",
        "сопрано",
        "высокий голос",
        "высокий женский",
        "высокий мужской",
        "голос высок",
        "высоким голос",
        "высокий тембр",
        "звонк",
        "тонкий голос",
    ]) {
        tags.push("high pitch");
    } else {
        tags.push("moderate pitch");
    }
    if contains(&["whisper", "шепот"]) {
        tags.push("whisper");
    }
    tags.join(", ")
}

fn seed(key: &str) -> u32 {
    let digest = Sha256::digest(key.as_bytes());
    u32::from_be_bytes(digest[..4].try_into().unwrap())
}

async fn profile(
    state: &AppState,
    settings: &SettingsMap,
    data: &Map<String, Value>,
    language: &str,
    probe: bool,
) -> io::Result<Profile> {
    if settings["tts_provider"] != "voicestudio" || !state.settings.tts_enabled(Some(settings)) {
        return Err(io::Error::other("VoiceStudio disabled"));
    }
    if role_tts::narrator(data) {
        let saved = narrator::History::load(settings, model(settings)).current;
        return materialize(
            state,
            settings,
            &saved.id,
            &saved.prompt,
            None,
            language,
            probe,
        )
        .await;
    }
    let speaker = role_tts::identity(data, settings)
        .ok_or_else(|| io::Error::other("Missing speaker identity"))?;
    materialize(
        state,
        settings,
        &speaker.id,
        &speaker.description,
        Some(&body_str(data, "pronouns")),
        language,
        probe,
    )
    .await
}

async fn materialize(
    state: &AppState,
    settings: &SettingsMap,
    id: &str,
    description: &str,
    pronouns: Option<&str>,
    language: &str,
    probe: bool,
) -> io::Result<Profile> {
    let model = model(settings);
    let dir = voice_dir(
        state.settings.settings_path().with_file_name("connectors"),
        model,
    );
    let lock = state.resource_lock(format!("voicestudio:{}:{id}", model.id()));
    let _guard = lock.lock().await;
    let (sample_language, transcript) = SAMPLES
        .iter()
        .copied()
        .find(|(code, _)| dir.join(format!("{id}.{code}.wav")).is_file())
        .unwrap_or(if language == "ru" {
            SAMPLES[0]
        } else {
            SAMPLES[1]
        });
    let path = dir.join(format!("{id}.{sample_language}.wav"));
    let audio = match fs::read(&path) {
        Ok(audio) => audio,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(&dir)?;
            let tags = if model == Model::VoxCpm2 && pronouns.is_none() {
                description.to_owned()
            } else {
                design_tags(pronouns.unwrap_or_default(), description)
            };
            let audio = state
                .voice_studio
                .synthesize(
                    target(settings),
                    transcript,
                    sample_language,
                    seed(id),
                    Voice::Design(&tags),
                    probe,
                )
                .await?;
            let mut file = tempfile::NamedTempFile::new_in(&dir)?;
            file.write_all(&audio)?;
            file.as_file().sync_all()?;
            file.persist(&path)?;
            audio
        }
        Err(error) => return Err(error),
    };
    Ok(Profile {
        wav: std::path::absolute(path)?,
        transcript,
        fingerprint: format!("{:x}", Sha256::digest(&audio)),
    })
}

fn language(state: &AppState) -> String {
    state
        .settings
        .response_language(None)
        .split('-')
        .next()
        .unwrap_or("en")
        .to_lowercase()
}

fn unavailable(error: io::Error) -> Response {
    tracing::warn!(%error, "VoiceStudio speech unavailable");
    json_response(
        StatusCode::SERVICE_UNAVAILABLE,
        &json!({"ok":false, "code":"tts_unavailable"}),
    )
}

pub(crate) async fn prepare(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let _guard = narrator::lock_for_speech(&state, &data).await;
    match profile(
        &state,
        &state.settings.get(),
        &data,
        &language(&state),
        false,
    )
    .await
    {
        Ok(_) => ok_json(&json!({"ok":true})),
        Err(error) => unavailable(error),
    }
}

pub(crate) async fn speech(state: &AppState, data: &Map<String, Value>, text: String) -> Response {
    synthesize(state, data, text, false).await
}

pub(crate) async fn test_voice(State(state): State<AppState>) -> Response {
    let line = if language(&state) == "ru" {
        "Ветер стих. За рекой зажглись первые огни."
    } else {
        "The wind fell silent. The first lights appeared across the river."
    };
    let data = Map::from_iter([("role".into(), json!("gm"))]);
    synthesize(&state, &data, line.into(), true).await
}

async fn synthesize(
    state: &AppState,
    data: &Map<String, Value>,
    text: String,
    probe: bool,
) -> Response {
    let _guard = narrator::lock_for_speech(state, data).await;
    let language = language(state);
    let settings = state.settings.get();
    let target = target(&settings);
    let profile = match profile(state, &settings, data, &language, probe).await {
        Ok(profile) => profile,
        Err(error) => return unavailable(error),
    };
    let delivery = if target.model == Model::OmniVoice && !role_tts::narrator(data) {
        data.get("delivery")
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .unwrap_or_default()
    } else {
        Delivery::Normal
    };
    let mut cache_id = format!(
        "voicestudio:{}:{}:{language}",
        target.model.id(),
        profile.fingerprint
    );
    if target.model == Model::OmniVoice {
        cache_id.push_str(&format!(":mastered-v1:{delivery:?}"));
    }
    let key = tts::cache_key(&cache_id, &text);
    let lock = state.resource_lock(format!("tts-clip:{key}"));
    let _guard = lock.lock().await;
    let dir = tts::cache_dir();
    let fmt = tts::tts_format();
    let cached = if probe {
        None
    } else {
        tts::cache_lookup(&dir, &cache_id, &text, fmt)
    };
    let clip = match cached {
        Some(clip) => clip,
        None => {
            let voice = Voice::Reference {
                wav: &profile.wav,
                transcript: profile.transcript,
                delivery,
            };
            let wav = match state
                .voice_studio
                .synthesize(target, &text, &language, seed(&key), voice, probe)
                .await
            {
                Ok(wav) => wav,
                Err(error) => return unavailable(error),
            };
            if probe {
                return tts_clip_response(wav, "audio/wav", "voicestudio");
            }
            let clip = tts::compress_audio(wav, fmt).await;
            tts::cache_store(&dir, &cache_id, &text, &clip.bytes, clip.ext);
            clip
        }
    };
    tts_clip_response(clip.bytes, clip.content_type, "voicestudio")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn russian_and_english_descriptions_use_omnivoice_tags() {
        assert_eq!(
            design_tags("", "A mature male storyteller with a warm, deep baritone"),
            "male, middle-aged, low pitch"
        );
        assert_eq!(
            design_tags("Женский", "Пожилая женщина с высоким голосом"),
            "female, elderly, high pitch"
        );
        assert_eq!(
            design_tags("М", "Молодой человек в женском костюме"),
            "male, young adult, moderate pitch"
        );
        assert_eq!(
            design_tags("", "Женщина, шёпот"),
            "female, moderate pitch, whisper"
        );
    }
}
