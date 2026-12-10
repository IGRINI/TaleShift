use axum::extract::{Path, State};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::json;

use crate::{
    connector_http_status, connector_id_from_path, invalid_connector_id_response, json_response,
    not_found, ok_json, AppState,
};

#[derive(Deserialize)]
pub(super) struct EndpointUpdate {
    base_url: String,
    api_key: Option<String>,
}

pub(super) async fn put(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(update): Json<EndpointUpdate>,
) -> Response {
    let id = match connector_id_from_path(id) {
        Ok(id) => id,
        Err(error) => return invalid_connector_id_response(error),
    };
    let Some(connector) = state
        .store
        .connector_registry()
        .and_then(|registry| registry.connector(&id))
    else {
        return not_found();
    };
    match connector
        .configure_endpoint(&update.base_url, update.api_key.as_deref())
        .await
    {
        Ok(saved) => ok_json(&json!({
            "ok": true, "connector_id": id, "endpoint": saved.endpoint,
            "models": saved.models, "default_model_id": saved.default_model_id
        })),
        Err(error) => json_response(
            connector_http_status(&error),
            &json!({
                "ok": false, "error": error.to_string()
            }),
        ),
    }
}
