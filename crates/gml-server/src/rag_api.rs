use axum::{body::Bytes, extract::State, http::StatusCode, response::Response};
use gml_config::{rag, RuntimeSettings};
use gml_llm::image_api::KeySource;
use serde_json::{json, Map, Value};

use crate::{json_response, ok_json, visuals::api_key::KeyUpdate, AppState};

pub(crate) fn validate(
    settings: &RuntimeSettings,
    patch: &Map<String, Value>,
) -> Result<(), &'static str> {
    if let Some(provider) = patch.get("rag_provider") {
        match provider.as_str() {
            Some("off") => {}
            Some("local") if settings.local_rag_available() => {}
            Some("openai") => {
                if rag::key(settings.settings_path()).source() == KeySource::Missing {
                    return Err("OpenAI RAG API key required");
                }
            }
            _ => return Err("Unsupported RAG provider"),
        }
    }
    if let Some(model) = patch.get("rag_openai_model") {
        if !model.as_str().is_some_and(|s| rag::MODELS.contains(&s)) {
            return Err("Unsupported OpenAI embedding model");
        }
    }
    Ok(())
}

pub(crate) async fn status(State(state): State<AppState>) -> Response {
    let source = rag::key(state.settings.settings_path()).source();
    ok_json(&json!({"ok": true, "source":source}))
}

pub(crate) async fn update(State(state): State<AppState>, body: Bytes) -> Response {
    let invalid = || {
        json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok":false,"error":"Cannot update OpenAI RAG API key"}),
        )
    };
    let Ok(action) = serde_json::from_slice::<KeyUpdate>(&body) else {
        return invalid();
    };
    let key = match &action {
        KeyUpdate::Save { api_key } => Some(api_key.as_str()),
        KeyUpdate::Remove => None,
    };
    let store = rag::key(state.settings.settings_path());
    if store.set(key).is_err() {
        return invalid();
    }
    ok_json(&json!({"ok":true,"source":store.source()}))
}
