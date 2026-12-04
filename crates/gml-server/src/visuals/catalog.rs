use std::num::NonZeroU16;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use gml_config::comfy::{ComfyTarget, Family};
use serde::Deserialize;
use serde_json::json;

use crate::{json_response, ok_json, AppState};

#[derive(Deserialize)]
pub(crate) struct CatalogQuery {
    port: Option<NonZeroU16>,
}

pub(crate) async fn get(
    State(state): State<AppState>,
    Path(family): Path<Family>,
    Query(query): Query<CatalogQuery>,
) -> Response {
    let target = ComfyTarget {
        family,
        port: query.port.map_or_else(
            || ComfyTarget::from(&state.settings.get()).port,
            NonZeroU16::get,
        ),
    };
    let Some(sidecar) = state
        .sidecar
        .filter(|s| s.image_available() && state.config.image_enabled)
    else {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": "Local image generation is unavailable"}),
        );
    };
    match sidecar.image_catalog(target).await {
        Ok(catalog) => ok_json(&json!({"ok": true, "catalog": catalog})),
        Err(error) => json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": error}),
        ),
    }
}
