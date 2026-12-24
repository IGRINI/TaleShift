use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};

const TARGET: Target<'static> = Target {
    runtime: "",
    model: Model::OmniVoice,
};

pub(super) fn path(state: &AppState, id: &str) -> PathBuf {
    state
        .settings
        .settings_path()
        .with_file_name("connectors")
        .join("omnivoice/profiles")
        .join(format!("{id}.safetensors"))
}

fn save(state: &AppState, id: &str, bytes: Vec<u8>) -> io::Result<Profile> {
    let path = path(state, id);
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(Profile::Tokens(bytes))
}

pub(super) fn legacy(state: &AppState, id: &str) -> Option<(PathBuf, &'static str)> {
    let root = state.settings.settings_path().with_file_name("connectors");
    let dir = voice_dir(root, Model::OmniVoice);
    SAMPLES.iter().find_map(|(lang, transcript)| {
        let wav = dir.join(format!("{id}.{lang}.wav"));
        wav.is_file().then_some((wav, *transcript))
    })
}

fn sample(language: &str) -> (&'static str, &'static str) {
    if language == "ru" {
        SAMPLES[0]
    } else {
        SAMPLES[1]
    }
}

pub(super) async fn materialize(
    state: &AppState,
    id: &str,
    description: &str,
    pronouns: Option<&str>,
    language: &str,
    probe: bool,
) -> io::Result<Profile> {
    match fs::read(path(state, id)) {
        Ok(bytes) => return Ok(Profile::Tokens(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let bytes = if let Some((wav, transcript)) = legacy(state, id) {
        let audio = STANDARD.encode(fs::read(wav)?);
        state
            .voice_studio
            .synthesize(
                TARGET,
                transcript,
                language,
                seed(id),
                Voice::Clone(&audio),
                probe,
            )
            .await?
    } else {
        let tags = design_tags(pronouns.unwrap_or_default(), description);
        let (lang, text) = sample(language);
        state
            .voice_studio
            .synthesize(TARGET, text, lang, seed(id), Voice::Design(&tags), probe)
            .await?
    };
    save(state, id, bytes)
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "Invalid voice sample")
}

pub(super) async fn clone_sample(
    state: &AppState,
    id: &str,
    data: &Map<String, Value>,
) -> io::Result<Profile> {
    let mut text = body_str(data, "transcript");
    let wav = data
        .get("audio_base64")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if wav.len() > 5_200_000 {
        return Err(invalid());
    }
    let bytes = STANDARD.decode(wav).map_err(|_| invalid())?;
    if bytes.len() < 44 || !bytes.starts_with(b"RIFF") || &bytes[8..12] != b"WAVE" {
        return Err(invalid());
    }
    if text.is_empty() {
        let sidecar = local_transcriber(state).ok_or_else(invalid)?;
        text = sidecar
            .transcribe(bytes.into(), "audio/wav")
            .await
            .map_err(io::Error::other)?;
    }
    if text.trim().is_empty() || text.chars().count() > 600 {
        return Err(invalid());
    }
    let profile = state
        .voice_studio
        .synthesize(
            TARGET,
            &text,
            &language(state),
            seed(id),
            Voice::Clone(wav),
            true,
        )
        .await?;
    save(state, id, profile)
}

pub(super) async fn cast(
    state: &AppState,
    settings: &SettingsMap,
    data: &Map<String, Value>,
) -> Response {
    if !selected(settings)
        || model(settings) != Model::OmniVoice
        || !state.settings.tts_enabled(Some(settings))
        || role_tts::narrator(data)
    {
        return changed();
    }
    let Some(speaker) = role_tts::identity(data, settings) else {
        return json_response(StatusCode::BAD_REQUEST, &json!({"ok":false}));
    };
    let id = speaker.id;
    let lock = state.resource_lock(format!("voicestudio:omnivoice:{id}"));
    let _guard = lock.lock().await;
    let profile = match body_str(data, "action").as_str() {
        "clone" => clone_sample(state, &id, data).await,
        "design" => {
            let description = body_str(data, "prompt");
            if description.is_empty() || description.chars().count() > 2000 {
                return json_response(StatusCode::BAD_REQUEST, &json!({"ok":false}));
            }
            let tags = design_tags("", &description);
            let (lang, text) = sample(&language(state));
            state
                .voice_studio
                .synthesize(TARGET, text, lang, seed(&id), Voice::Design(&tags), true)
                .await
                .and_then(|bytes| save(state, &id, bytes))
        }
        _ => return json_response(StatusCode::BAD_REQUEST, &json!({"ok":false})),
    };
    match profile {
        Ok(profile) => ok_json(&json!({"ok":true, "voice_id":profile.fingerprint()})),
        Err(error) => unavailable(error),
    }
}

pub(super) async fn preview(state: &AppState, profile: &Profile) -> Response {
    let (lang, text) = sample(&language(state));
    match state
        .voice_studio
        .synthesize(
            TARGET,
            text,
            lang,
            seed(&profile.fingerprint()),
            profile.voice(&Style::default()),
            true,
        )
        .await
    {
        Ok(wav) => tts_clip_response(wav, "audio/wav", "omnivoice"),
        Err(error) => unavailable(error),
    }
}

pub(super) fn style(settings: &SettingsMap, data: &Map<String, Value>) -> Option<Style> {
    let mut base = settings
        .get("omnivoice_style")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !role_tts::narrator(data) {
        base = json!({"speed":base.get("speed").and_then(Value::as_f64).unwrap_or(1.0)});
    }
    if let Some(style) = data.get("style") {
        base.as_object_mut()?.extend(style.as_object()?.clone());
    }
    let mut style = serde_json::from_value::<Style>(base).ok()?;
    if !style.valid() {
        return None;
    }
    if !role_tts::narrator(data) {
        style.cue(&body_str(data, "delivery"));
    }
    Some(style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_audio::omnivoice::{Emotion, Reaction};

    #[test]
    fn only_speed_is_shared_between_narrator_and_cast() {
        let settings = SettingsMap::from([(
            "omnivoice_style".into(),
            json!({
                "speed": 0.9, "emotion": "happy", "whisper": true
            }),
        )]);
        let read = |value: Value| style(&settings, value.as_object().unwrap());
        let gm = read(json!({"role":"gm"})).unwrap();
        assert_eq!(gm.emotion, Emotion::Happy);
        assert!(gm.whisper);
        let npc = read(json!({"role":"npc","style":{"emotion":"sad"},"delivery":"sigh"})).unwrap();
        assert_eq!(npc.emotion, Emotion::Sad);
        assert_eq!(npc.speed, 0.9);
        assert_eq!(npc.reaction, Reaction::Sigh);
        assert!(!npc.whisper);
        assert!(read(json!({"role":"gm","style":{"speed":-1}})).is_none());
        assert!(read(json!({"role":"gm","style":{"instructions":"bad"}})).is_none());
    }
}
