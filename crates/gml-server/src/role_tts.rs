use gml_config::SettingsMap;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{body_str, local_tts_available, openai_tts, voice_studio, AppState};

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PlaybackStage {
    Context,
    Network,
    Service,
    Decode,
    Playback,
    Empty,
}

pub(crate) async fn playback_error(
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::Json(stage): axum::Json<PlaybackStage>,
) -> axum::http::StatusCode {
    let settings = state.settings.get();
    tracing::warn!(?stage, provider = %settings["tts_provider"], "Speech playback failed in client");
    axum::http::StatusCode::NO_CONTENT
}

pub(crate) fn availability(state: &AppState, settings: &SettingsMap) -> Result<(), &'static str> {
    match settings["tts_provider"].as_str() {
        Some("openai") if !openai_tts::available(state) => Err("OpenAI TTS API key required"),
        Some("omnivoice" | "voicestudio") if voice_studio::project(settings).is_none() => {
            if voice_studio::model(settings) == gml_audio::voice_studio::Model::OmniVoice {
                return Err("OmniVoice unavailable. Run setup.cmd -OmniVoiceOnly.");
            }
            Err("VoiceStudio runtime or selected model unavailable")
        }
        Some("local") if !local_tts_available(state) => {
            Err("Local TTS is not installed. Run setup.cmd with the Voice or Full profile.")
        }
        Some("openai" | "voicestudio" | "omnivoice" | "local") => Ok(()),
        _ => Err("Unsupported speech provider"),
    }
}

pub(crate) fn validate(state: &AppState, patch: &Map<String, Value>) -> Result<(), &'static str> {
    if let Some(words) = patch.get("omnivoice_lexicon") {
        voice_studio::lexicon::parse(words.as_str().ok_or("Invalid pronunciation list")?)?;
    }
    if let Some(style) = patch.get("omnivoice_style") {
        if !serde_json::from_value::<gml_audio::omnivoice::Style>(style.clone())
            .is_ok_and(|s| s.valid() && s.reaction == gml_audio::omnivoice::Reaction::None)
        {
            return Err("Invalid OmniVoice style");
        }
    }
    if !patch.contains_key("tts_enabled")
        && !patch.contains_key("tts_provider")
        && !patch.contains_key("voicestudio_runtime")
        && !patch.contains_key("voicestudio_model")
    {
        return Ok(());
    }
    if let Some(value) = patch.get("voicestudio_model") {
        if value
            .as_str()
            .and_then(gml_audio::voice_studio::Model::from_id)
            .is_none()
        {
            return Err("Unsupported VoiceStudio model");
        }
    }
    let mut next = state.settings.get();
    next.extend(patch.clone());
    if let Some(value) = patch.get("voicestudio_runtime") {
        let path = value.as_str().ok_or("Invalid VoiceStudio path")?;
        if !path.trim().is_empty()
            && gml_audio::voice_studio::Model::VoxCpm2
                .project(path)
                .is_none()
        {
            return Err("VoiceStudio runtime or selected model unavailable");
        }
    }
    match next["tts_provider"].as_str() {
        Some("local") => Ok(()),
        Some("voicestudio" | "omnivoice" | "openai")
            if next["tts_enabled"].as_bool() == Some(false) =>
        {
            Ok(())
        }
        _ => availability(state, &next),
    }
}

pub(crate) fn narrator(data: &Map<String, Value>) -> bool {
    data.get("role").and_then(Value::as_str).map(str::trim) == Some("gm")
}

pub(crate) struct Speaker {
    pub id: String,
    pub name: String,
    pub description: String,
}

pub(crate) fn identity(data: &Map<String, Value>, settings: &SettingsMap) -> Option<Speaker> {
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
            (
                json!(["npc", chat, id]),
                format!("TaleShift NPC {name}"),
                description,
            )
        }
        _ => return None,
    };
    Some(Speaker {
        id: format!("{:x}", Sha256::digest(identity.to_string())),
        name: name.chars().take(256).collect(),
        description: prompt.chars().take(2000).collect(),
    })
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
        assert!(original.description.contains("red cloak"));
        data["current_appearance"] = json!("blue cloak");
        assert_eq!(original.id, cast(&data).id);
        data["npc_id"] = json!("b");
        assert_ne!(original.id, cast(&data).id);
        data["npc_id"] = json!("a");
        data["chat_id"] = json!("2");
        assert_ne!(original.id, cast(&data).id);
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
        assert_ne!(cast("warm baritone").id, cast("bright tenor").id);
    }
}
