use axum::{extract::State, http::StatusCode, response::Response, Json};
use gml_llm::image_api::KeySource;
use serde::Deserialize;
use serde_json::json;

use crate::{json_response, not_found, ok_json, AppState};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum KeyUpdate {
    Save { api_key: String },
    Remove,
}

pub(crate) fn readiness(state: &AppState) -> (bool, String) {
    match state.image_api.as_ref().map(|api| api.key_source()) {
        Some(KeySource::File | KeySource::Environment) => (true, String::new()),
        Some(KeySource::Missing) => (false, "OpenAI image API key required".into()),
        None => (false, "Image API unavailable".into()),
    }
}

pub(crate) async fn status(State(state): State<AppState>) -> Response {
    let Some(api) = &state.image_api else {
        return not_found();
    };
    ok_json(&json!({"ok":true, "source":api.key_source()}))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Json(update): Json<KeyUpdate>,
) -> Response {
    let Some(api) = &state.image_api else {
        return not_found();
    };
    let key = match &update {
        KeyUpdate::Save { api_key } => Some(api_key.as_str()),
        KeyUpdate::Remove => None,
    };
    if api.set_key(key).is_err() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok":false, "error":"Unable to update OpenAI image API key"}),
        );
    }
    ok_json(&json!({"ok":true, "source":api.key_source()}))
}
