use super::{error, reference, revision_conflict, stored, studio_response, MapQuery};
use crate::{image_debug, visuals, AppState};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use gml_world::atlas::AtlasSettings;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(super) struct ArtRequest {
    seed: u32,
    settings: AtlasSettings,
    base_revision: Option<String>,
    connector_id: Option<String>,
    model_id: Option<String>,
}

pub(super) async fn generate(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ArtRequest>,
) -> Result<Response, Response> {
    if !crate::image_generation_enabled(&state) {
        return Err(error(
            StatusCode::SERVICE_UNAVAILABLE,
            "image generation disabled",
        ));
    }
    let world_id = id.clone();
    let (saved, world) = stored(&state, move |store| {
        Ok((store.world_atlas(&world_id)?, store.get_world(&world_id)?))
    })
    .await?;
    if saved.map.seed != request.seed
        || saved.map.settings != request.settings
        || request
            .base_revision
            .as_ref()
            .is_some_and(|revision| *revision != saved.revision())
    {
        return Err(revision_conflict());
    }
    let (saved, reference, width, height) = tokio::task::spawn_blocking(move || {
        let (image, width, height) = reference::reference(&saved.map)?;
        Ok::<_, String>((saved, image, width, height))
    })
    .await
    .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?
    .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let lore = &world["world_lore"];
    let prompt = format!("Redraw the attached terrain map as a top-down cartographic illustration for this setting. Match its orientation, framing, coastlines and biome boundaries exactly. Blue marks water, green marks vegetation, tan marks dry land, and gray marks mountains. Keep the terrain free of text, markers, buildings, legends and borders. Map art direction: {}",
        lore["world_map_prompt_en"].as_str().unwrap_or_default());
    let setting = [
        &world["title"],
        &lore["genre"],
        &lore["tone"],
        &lore["public_premise"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .collect::<Vec<_>>()
    .join(". ");
    let data = json!({
        "prompt":prompt, "world_visual":"map", "width":width, "height":height,
        "batch":1, "require_references":true, "edit_picture":true,
        "connector_id":request.connector_id, "model_id":request.model_id,
        "setting_context":setting,
    });
    let generated = image_debug::track(
        &state,
        "world_atlas",
        &id,
        visuals::references::from_request(&state, data.as_object().unwrap().clone(), &[reference]),
    )
    .await
    .map_err(|e| error(e.status, e.message))?;
    let asset =
        crate::dialog_visual_asset(&generated).map_err(|e| error(StatusCode::BAD_GATEWAY, e))?;
    let bytes = crate::fetch_generated_image_bytes(&state, &asset.url)
        .await
        .map_err(|e| error(StatusCode::BAD_GATEWAY, e))?;
    let extension = crate::image_extension_from_bytes(&bytes)
        .ok_or_else(|| error(StatusCode::BAD_GATEWAY, "unsupported atlas image"))?;
    let world_id = id.clone();
    let saved = stored(&state, move |store| {
        store.save_atlas_art(&world_id, &saved.map, extension, &bytes)
    })
    .await?
    .ok_or_else(|| {
        error(
            StatusCode::CONFLICT,
            "the world map changed while rendering",
        )
    })?;
    Ok(crate::ok_json(
        &studio_response(&id, &saved, &MapQuery::default())
            .map_err(|e| error(StatusCode::BAD_REQUEST, e))?,
    ))
}
