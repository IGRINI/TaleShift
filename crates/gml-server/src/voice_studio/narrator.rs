use super::*;
use serde::{Deserialize, Serialize};
use tokio::sync::OwnedMutexGuard;

const HISTORY: &str = "voicestudio_narrators";
const SELECTION: &str = "voicestudio_voice";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Variant {
    pub(super) id: String,
    pub(super) prompt: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) cloned: bool,
}

impl Variant {
    fn original(prompt: &str) -> Self {
        let hash = Sha256::digest(json!(["gm", prompt]).to_string());
        Self {
            id: format!("{hash:x}"),
            prompt: prompt.into(),
            cloned: false,
        }
    }

    fn generate(prompt: &str) -> Self {
        Self {
            id: uuid::Uuid::new_v4().simple().to_string(),
            prompt: prompt.into(),
            cloned: false,
        }
    }

    fn valid(&self) -> bool {
        (self.id.len() == 32 && self.id.bytes().all(|c| c.is_ascii_hexdigit()))
            || self.id == Self::original(&self.prompt).id
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct History {
    pub(super) current: Variant,
    previous: Option<Variant>,
    latest: Option<Variant>,
    older: Option<Variant>,
}

impl History {
    pub(super) fn load(settings: &SettingsMap, model: Model) -> Self {
        settings
            .get(HISTORY)
            .and_then(|all| all.get(model.id()))
            .and_then(|v| serde_json::from_value::<Self>(v.clone()).ok())
            .filter(|history| history.voices().all(Variant::valid))
            .unwrap_or_else(|| Self {
                current: Variant::original(settings["tts_gm_prompt"].as_str().unwrap_or_default()),
                previous: None,
                latest: None,
                older: None,
            })
    }

    fn voices(&self) -> impl Iterator<Item = &Variant> {
        std::iter::once(&self.current)
            .chain(&self.previous)
            .chain(&self.latest)
            .chain(&self.older)
    }

    fn find(&self, id: &str) -> Option<&Variant> {
        self.voices().find(|voice| voice.id == id)
    }

    fn push(&mut self, voice: Variant) {
        self.older = self.latest.replace(voice);
    }

    fn select(&mut self, voice: Variant) {
        if self.current.id != voice.id {
            self.previous = Some(std::mem::replace(&mut self.current, voice));
        }
    }

    fn prune(&self, state: &AppState, model: Model, before: &Self) {
        let dir = voice_dir(
            state.settings.settings_path().with_file_name("connectors"),
            model,
        );
        for voice in before.voices().filter(|v| self.find(&v.id).is_none()) {
            remove_sample(&dir, &voice.id);
            if model == Model::OmniVoice {
                remove_profile(state, &voice.id);
            }
        }
    }
}

fn remove_profile(state: &AppState, id: &str) {
    if let Err(e) = fs::remove_file(profiles::path(state, id)) {
        if e.kind() != io::ErrorKind::NotFound {
            tracing::warn!(%e, "Could not remove expired narrator profile");
        }
    }
}

fn remove_sample(dir: &std::path::Path, id: &str) {
    for (lang, _) in SAMPLES {
        if let Err(e) = fs::remove_file(dir.join(format!("{id}.{lang}.wav"))) {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::warn!(%e, "Could not remove expired narrator sample");
            }
        }
    }
}

async fn lock(state: &AppState) -> OwnedMutexGuard<()> {
    state
        .resource_lock("voicestudio:narrator".into())
        .lock_owned()
        .await
}

pub(super) async fn lock_for_speech(
    state: &AppState,
    data: &Map<String, Value>,
) -> Option<OwnedMutexGuard<()>> {
    if role_tts::narrator(data) {
        Some(lock(state).await)
    } else {
        None
    }
}

fn stale() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "Voice selection expired")
}

pub(crate) async fn update(
    state: &AppState,
    mut patch: Map<String, Value>,
) -> io::Result<SettingsMap> {
    patch.remove(HISTORY);
    if ![
        SELECTION,
        "tts_gm_prompt",
        "voicestudio_model",
        "tts_provider",
    ]
    .iter()
    .any(|key| patch.contains_key(*key))
    {
        return state.settings.try_update(Some(&patch));
    }
    let _guard = lock(state).await;
    let settings = state.settings.get();
    let mut next = settings.clone();
    next.extend(patch.clone());
    let mut all = settings.get(HISTORY).cloned().unwrap_or_else(|| json!({}));
    if selected(&settings) {
        let active = model(&settings);
        all[active.id()] = json!(History::load(&settings, active));
    }
    let selection_patch = patch.remove(SELECTION);
    let model = model(&next);
    let before = History::load(&settings, model);
    let mut history = before.clone();
    if selected(&next) {
        if next["tts_provider"] == "omnivoice" {
            patch.insert("voicestudio_model".into(), json!("omnivoice"));
        }
        if let Some(ref selection) = selection_patch {
            if selection["model"] != model.id() || next["tts_enabled"] != true {
                return Err(stale());
            }
            let id = selection["id"].as_str().ok_or_else(stale)?;
            let voice = history.find(id).cloned().ok_or_else(stale)?;
            history.select(voice);
        } else if let Some(prompt) = patch.get("tts_gm_prompt").and_then(Value::as_str) {
            let prompt = prompt.trim().chars().take(2000).collect::<String>();
            if !prompt.is_empty() && prompt != history.current.prompt {
                history.select(Variant::original(&prompt));
            }
        }
        patch.insert("tts_gm_prompt".into(), json!(history.current.prompt));
        all[model.id()] = json!(history);
    } else if selection_patch.is_some() {
        return Err(stale());
    }
    if all.as_object().is_some_and(|v| !v.is_empty()) {
        patch.insert(HISTORY.into(), all);
    }
    let saved = state.settings.try_update(Some(&patch))?;
    history.prune(state, model, &before);
    Ok(saved)
}

fn response(settings: &SettingsMap, history: &History) -> Response {
    ok_json(&json!({"ok": true, "model": model(settings).id(), "voices": history}))
}

pub(crate) async fn list(State(state): State<AppState>) -> Response {
    let settings = state.settings.get();
    response(&settings, &History::load(&settings, model(&settings)))
}

pub(crate) async fn action(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let _guard = lock(&state).await;
    let settings = state.settings.get();
    let model = model(&settings);
    let conflict = || {
        json_response(
            StatusCode::CONFLICT,
            &json!({"ok":false,"code":"voice_changed"}),
        )
    };
    if !selected(&settings)
        || !state.settings.tts_enabled(Some(&settings))
        || body_str(&data, "model") != model.id()
    {
        return conflict();
    }
    let before = History::load(&settings, model);
    let action = body_str(&data, "action");
    let voice = match action.as_str() {
        "listen" => {
            let Some(v) = before.find(&body_str(&data, "id")) else {
                return conflict();
            };
            v.clone()
        }
        "generate" | "clone" => {
            let prompt = body_str(&data, "prompt");
            if prompt.is_empty() || prompt.chars().count() > 2000 {
                return json_response(StatusCode::BAD_REQUEST, &json!({"ok":false}));
            }
            let mut voice = Variant::generate(&prompt);
            voice.cloned = action == "clone";
            if voice.cloned && model != Model::OmniVoice {
                return conflict();
            }
            voice
        }
        _ => return json_response(StatusCode::BAD_REQUEST, &json!({"ok":false})),
    };
    if action == "listen" && model == Model::OmniVoice {
        if !profiles::path(&state, &voice.id).is_file() {
            if voice.cloned {
                return conflict();
            }
            if let Some((wav, _)) = profiles::legacy(&state, &voice.id) {
                return match fs::read(wav) {
                    Ok(bytes) => tts_clip_response(bytes, "audio/wav", "omnivoice"),
                    Err(error) => unavailable(error),
                };
            }
        }
    }
    let result = if action == "clone" {
        profiles::clone_sample(&state, &voice.id, &data).await
    } else {
        materialize(
            &state,
            &settings,
            &voice.id,
            &voice.prompt,
            None,
            &language(&state),
            true,
        )
        .await
    };
    let profile = match result {
        Ok(profile) => profile,
        Err(e) => return unavailable(e),
    };
    if action == "listen" {
        return match &profile {
            Profile::Tokens(_) => profiles::preview(&state, &profile).await,
            Profile::Sample { wav, .. } => match fs::read(wav) {
                Ok(bytes) => tts_clip_response(bytes, "audio/wav", "voicestudio"),
                Err(error) => unavailable(error),
            },
        };
    }
    let id = voice.id.clone();
    let mut history = before.clone();
    history.push(voice);
    let mut all = settings.get(HISTORY).cloned().unwrap_or_else(|| json!({}));
    all[model.id()] = json!(history);
    let patch = Map::from_iter([(HISTORY.into(), all)]);
    if let Err(e) = state.settings.try_update(Some(&patch)) {
        match profile {
            Profile::Sample { wav, .. } => {
                let _ = fs::remove_file(wav);
            }
            Profile::Tokens(_) => remove_profile(&state, &id),
        }
        return unavailable(e);
    }
    history.prune(&state, model, &before);
    response(&settings, &history)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regenerating_preserves_saved_pair_and_only_last_two_drafts() {
        let current = Variant::original("old");
        let mut history = History {
            current: current.clone(),
            previous: None,
            latest: None,
            older: None,
        };
        let saved = Variant::generate("new");
        history.push(saved.clone());
        history.select(saved.clone());
        let mut drafts = vec![];
        for _ in 0..4 {
            let voice = Variant::generate("new");
            history.push(voice.clone());
            drafts.push(voice);
        }
        assert_eq!(history.current.id, saved.id);
        assert_eq!(history.previous.as_ref().unwrap().id, current.id);
        assert!(history.find(&drafts[1].id).is_none());
        assert_eq!(history.older.as_ref().unwrap().id, drafts[2].id);
        assert_eq!(history.latest.as_ref().unwrap().id, drafts[3].id);
        assert_ne!(seed(&drafts[2].id), seed(&drafts[3].id));
        history.select(current);
        assert_eq!(history.previous.unwrap().id, saved.id);
    }
}
