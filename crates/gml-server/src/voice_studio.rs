use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};

use axum::{body::Bytes, extract::State, http::StatusCode, response::Response};
use gml_audio::{
    omnivoice::Style,
    tts,
    voice_studio::{Model, Target, Voice},
};
use gml_config::SettingsMap;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{body_str, json_response, ok_json, parse_body, role_tts, tts_clip_response, AppState};

pub(super) mod lexicon;
pub(crate) mod narrator;
mod profiles;

const SAMPLES: [(&str, &str); 2] = [
    ("ru", "На краю леса стоял старый дом. В окне горел свет, и ветер тихо шевелил ветви у крыльца."),
    ("en", "There was an old house at the edge of the forest. A light shone in the window, and the wind stirred the branches by the door."),
];

pub(crate) fn runtime(settings: &SettingsMap) -> &str {
    settings["voicestudio_runtime"].as_str().unwrap_or_default()
}

pub(crate) fn local_transcriber(state: &AppState) -> Option<&gml_audio::Sidecar> {
    let sidecar = state.sidecar.as_deref().filter(|s| s.stt_enabled())?;
    let url = sidecar
        .snapshot()
        .base_url
        .parse::<axum::http::Uri>()
        .ok()?;
    matches!(url.host(), Some("localhost" | "127.0.0.1" | "[::1]")).then_some(sidecar)
}

pub(crate) fn selected(settings: &SettingsMap) -> bool {
    matches!(
        settings["tts_provider"].as_str(),
        Some("voicestudio" | "omnivoice")
    )
}

pub(crate) fn model(settings: &SettingsMap) -> Model {
    if settings["tts_provider"] == "omnivoice" {
        return Model::OmniVoice;
    }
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

enum Profile {
    Tokens(Vec<u8>),
    Sample {
        wav: PathBuf,
        transcript: &'static str,
        fingerprint: String,
    },
}

impl Profile {
    fn fingerprint(&self) -> String {
        match self {
            Self::Tokens(bytes) => format!("{:x}", Sha256::digest(bytes)),
            Self::Sample { fingerprint, .. } => fingerprint.clone(),
        }
    }

    fn voice<'a>(&'a self, style: &'a Style) -> Voice<'a> {
        match self {
            Self::Tokens(bytes) => Voice::Profile { bytes, style },
            Self::Sample {
                wav, transcript, ..
            } => Voice::Reference { wav, transcript },
        }
    }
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
    } else if contains(&["teenager", "teenage", "подрост"]) {
        tags.push("teenager");
    } else if contains(&["child", "ребенок", "детский голос", "мальчик", "девочка"])
    {
        tags.push("child");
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
    if let Some(accent) = [
        "american accent",
        "british accent",
        "australian accent",
        "chinese accent",
        "canadian accent",
        "indian accent",
        "korean accent",
        "portuguese accent",
        "russian accent",
        "japanese accent",
    ]
    .into_iter()
    .find(|tag| text.contains(tag))
    {
        tags.push(accent);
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
    if !selected(settings) || !state.settings.tts_enabled(Some(settings)) {
        return Err(io::Error::other("Role speech disabled"));
    }
    if role_tts::narrator(data) {
        let saved = narrator::History::load(settings, model(settings)).current;
        if saved.cloned && !profiles::path(state, &saved.id).is_file() {
            return Err(io::Error::other("Missing cloned narrator"));
        }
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
    if model == Model::OmniVoice {
        return profiles::materialize(state, id, description, pronouns, language, probe).await;
    }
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
    Ok(Profile::Sample {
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
    if error.kind() == io::ErrorKind::InvalidInput {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok":false,"code":"invalid_voice_sample"}),
        );
    }
    if error.kind() == io::ErrorKind::WouldBlock {
        return json_response(
            StatusCode::TOO_MANY_REQUESTS,
            &json!({"ok":false,"code":"tts_busy"}),
        );
    }
    tracing::warn!(%error, "Local speech unavailable");
    json_response(
        StatusCode::SERVICE_UNAVAILABLE,
        &json!({"ok":false, "code":"tts_unavailable"}),
    )
}

pub(crate) async fn prepare(
    State(state): State<AppState>,
    uri: axum::extract::OriginalUri,
    body: Bytes,
) -> Response {
    let data = parse_body(&body);
    let settings = state.settings.get();
    if uri.path() == "/tts/omnivoice/voice" && model(&settings) != Model::OmniVoice {
        return changed();
    }
    if data.contains_key("action") {
        return profiles::cast(&state, &settings, &data).await;
    }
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

fn changed() -> Response {
    json_response(
        StatusCode::CONFLICT,
        &json!({"ok":false, "code":"voice_changed"}),
    )
}

pub(crate) async fn unload(State(state): State<AppState>) -> Response {
    if model(&state.settings.get()) != Model::OmniVoice {
        return changed();
    }
    state.voice_studio.unload().await;
    ok_json(&json!({"ok":true}))
}

pub(crate) async fn test_voice(
    State(state): State<AppState>,
    uri: axum::extract::OriginalUri,
    body: Bytes,
) -> Response {
    let line = if language(&state) == "ru" {
        "Ветер стих. За рекой зажглись первые огни."
    } else {
        "The wind fell silent. The first lights appeared across the river."
    };
    let mut data = parse_body(&body);
    data.insert("role".into(), json!("gm"));
    if uri.path() == "/tts/omnivoice/test" {
        data.insert("provider".into(), json!("omnivoice"));
    }
    let text = body_str(&data, "text");
    synthesize(
        &state,
        &data,
        if text.is_empty() { line.into() } else { text },
        true,
    )
    .await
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
    if data.get("provider").is_some_and(|p| p == "omnivoice") && target.model != Model::OmniVoice {
        return changed();
    }
    let text = if target.model == Model::OmniVoice {
        let lexicon = settings
            .get("omnivoice_lexicon")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(spoken) = lexicon::speak(text, lexicon) else {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok":false,"code":"tts_text_too_long"}),
            );
        };
        spoken
    } else {
        text
    };
    let style = if target.model == Model::OmniVoice {
        let Some(style) = profiles::style(&settings, data) else {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok":false,"code":"invalid_voice_style"}),
            );
        };
        style
    } else {
        Style::default()
    };
    let profile = match profile(state, &settings, data, &language, probe).await {
        Ok(profile) => profile,
        Err(error) => return unavailable(error),
    };
    let mut cache_id = format!(
        "voicestudio:{}:{}:{language}",
        target.model.id(),
        profile.fingerprint()
    );
    if target.model == Model::OmniVoice {
        cache_id.push_str(&format!(":native-v1:{}", json!(style)));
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
            let voice = profile.voice(&style);
            let wav = match state
                .voice_studio
                .synthesize(target, &text, &language, seed(&key), voice, probe)
                .await
            {
                Ok(wav) => wav,
                Err(error) => return unavailable(error),
            };
            if probe {
                return tts_clip_response(wav, "audio/wav", target.model.id());
            }
            let clip = tts::compress_audio(wav, fmt).await;
            tts::cache_store(&dir, &cache_id, &text, &clip.bytes, clip.ext);
            clip
        }
    };
    tts_clip_response(clip.bytes, clip.content_type, target.model.id())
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
