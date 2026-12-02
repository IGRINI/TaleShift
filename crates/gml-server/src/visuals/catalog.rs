use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use gml_config::runtime_settings::IMAGE_WORKFLOWS;
use serde_json::json;

use crate::{json_response, ok_json, AppState};

pub(crate) async fn get(State(state): State<AppState>, Path(workflow): Path<String>) -> Response {
    if !IMAGE_WORKFLOWS.contains(&workflow.as_str()) {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "Unknown image workflow"}),
        );
    }
    let Some(sidecar) = state
        .sidecar
        .filter(|s| s.image_available() && state.config.image_enabled)
    else {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": "Local image generation is unavailable"}),
        );
    };
    match sidecar.image_catalog(&workflow).await {
        Ok(catalog) => ok_json(&json!({"ok": true, "catalog": catalog})),
        Err(error) => json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": error}),
        ),
    }
}
