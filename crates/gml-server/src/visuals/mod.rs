//! Generated visuals of a running game: location art, character portraits and
//! the pictures a character is shown in on request.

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
pub(crate) mod prompt_model;
pub(crate) mod prompts;
pub(crate) mod redraw;
pub(crate) mod references;
pub(crate) mod regen;
pub(crate) mod scene;
pub(crate) mod upload;

pub(crate) async fn validate_codex_image_model(
    state: &crate::AppState,
    value: &serde_json::Value,
) -> Result<(), String> {
    let model = value.as_str().unwrap_or_default().trim();
    if model == gml_config::CODEX_IMAGE_MODEL
        || model == image_model(gml_config::IMAGE_PROVIDER_CODEX, &state.settings.get())
    {
        return Ok(());
    }
    let id = gml_llm::ConnectorId::new("codex").expect("valid Codex connector");
    let binding = gml_llm::ModelBinding::new(id, model).map_err(|error| error.to_string())?;
    match crate::validate_binding_for_use(state, &binding).await? {
        Some(row) if !row.configured_fallback => Ok(()),
        _ => Err("Codex image model is unavailable in the connected account".into()),
    }
}

pub(crate) fn image_model<'a>(provider: &str, settings: &'a gml_config::SettingsMap) -> &'a str {
    match provider {
        gml_config::IMAGE_PROVIDER_CODEX => settings
            .get("image_codex_model")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(gml_config::CODEX_IMAGE_MODEL),
        gml_config::IMAGE_PROVIDER_GROK_QUALITY => "grok-imagine-image-quality",
        gml_config::IMAGE_PROVIDER_GROK => "grok-imagine-image",
        _ => settings
            .get("image_model")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
    }
}
