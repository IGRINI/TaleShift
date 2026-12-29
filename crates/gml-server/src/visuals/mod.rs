//! Generated visuals of a running game: location art, character portraits and
//! the pictures a character is shown in on request.

pub(crate) mod api_key;
pub(crate) mod catalog;
pub(crate) mod comfy;
pub(crate) mod critic;
pub(crate) mod dialog;
pub(crate) mod director;
pub(crate) mod deferred;
pub(crate) mod english;
pub(crate) mod illustrations;
pub(crate) mod library;
pub(crate) mod moment;
pub(crate) mod portrait;
pub(crate) mod prompt_model;
pub(crate) mod prompts;
pub(crate) mod redraw;
pub(crate) mod references;
pub(crate) mod regen;
mod romance;
pub(crate) mod scene;
pub(crate) mod upload;

pub(crate) fn remote_reference_limit(provider: &str) -> usize {
    match provider {
        gml_config::IMAGE_PROVIDER_CODEX => gml_config::CODEX_IMAGE_REFERENCES,
        gml_config::IMAGE_PROVIDER_OPENAI => gml_config::OPENAI_IMAGE_REFERENCES,
        _ => 6,
    }
}

pub(crate) fn image_model<'a>(provider: &str, settings: &'a gml_config::SettingsMap) -> &'a str {
    match provider {
        gml_config::IMAGE_PROVIDER_CODEX => gml_config::CODEX_IMAGE_MODEL,
        gml_config::IMAGE_PROVIDER_OPENAI => settings
            .get("image_openai_model")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(gml_config::OPENAI_IMAGE_MODELS[0]),
        gml_config::IMAGE_PROVIDER_GROK_QUALITY => "grok-imagine-image-quality",
        gml_config::IMAGE_PROVIDER_GROK => "grok-imagine-image",
        _ => settings
            .get("image_model")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
    }
}
