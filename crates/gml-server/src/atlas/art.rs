use super::{error, reference, revision_conflict, stored, studio_response, MapQuery};
use crate::{image_debug, visuals, AppState, ImageServiceError};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use gml_llm::ModelBinding;
use gml_persistence::world_store::atlas::SavedAtlas;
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
    art_direction: Option<String>,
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
    let _guard = state
        .resource_lock(format!("atlas-art/{id}"))
        .lock_owned()
        .await;
    let world_id = id.clone();
    let (saved, mut world) = stored(&state, move |store| {
        Ok((store.world_atlas(&world_id)?, store.get_world(&world_id)?))
    })
    .await?;
    if let Some(direction) = request.art_direction {
        if !world["world_lore"].is_object() {
            world["world_lore"] = json!({});
        }
        world["world_lore"]["world_map_prompt_en"] = json!(direction);
    }
    if saved.map.seed != request.seed
        || saved.map.settings != request.settings
        || request
            .base_revision
            .as_ref()
            .is_some_and(|revision| *revision != saved.revision())
    {
        return Err(revision_conflict());
    }
    let binding_data = json!({"connector_id":request.connector_id, "model_id":request.model_id});
    let binding = crate::requested_binding(
        &state,
        binding_data.as_object().unwrap(),
        state.store.default_binding(),
    )
    .map_err(|why| error(StatusCode::BAD_REQUEST, why))?;
    let saved = render(&state, &id, saved, &world, &binding)
        .await
        .map_err(|why| error(why.status, why.message))?;
    Ok(crate::ok_json(
        &studio_response(&state, &id, &saved, &MapQuery::default())
            .map_err(|e| error(StatusCode::BAD_REQUEST, e))?,
    ))
}

pub(crate) async fn render(
    state: &AppState,
    id: &str,
    saved: SavedAtlas,
    world: &Value,
    binding: &ModelBinding,
) -> Result<SavedAtlas, ImageServiceError> {
    let internal = |why: String| ImageServiceError::new(StatusCode::INTERNAL_SERVER_ERROR, why);
    let upstream = |why: String| ImageServiceError::new(StatusCode::BAD_GATEWAY, why);
    if !crate::image_generation_enabled(state) {
        return Err(ImageServiceError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "image generation disabled",
        ));
    }
    let (saved, reference, width, height) = tokio::task::spawn_blocking(move || {
        let (image, width, height) = reference::reference(&saved.map)?;
        Ok::<_, String>((saved, image, width, height))
    })
    .await
    .map_err(|e| internal(e.to_string()))?
    .map_err(internal)?;
    let lore = &world["world_lore"];
    let palette = serde_json::to_string(&saved.map.biomes).map_err(|e| internal(e.to_string()))?;
    let prompt = format!(
        "Redraw the attached terrain map as a top-down cartographic illustration for this setting. \
         Match its orientation, framing, coastlines and biome boundaries exactly. Keep the small \
         offshore islands and enclosed lakes where shown. Thin strokes across the land mark river \
         courses; trace their tributary junctions and outlets into the same bodies of water. \
         Use this colour key to depict the terrain of each biome: {palette}. Keep the terrain free \
         of text, markers, buildings, legends and borders. Map art direction: {}",
        lore["world_map_prompt_en"].as_str().unwrap_or_default()
    );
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
        "batch":1, "require_references":true, "edit_picture":true, "use_requested_size":true,
        "setting_context":setting,
    });
    let generated = image_debug::track(
        state,
        "world_atlas",
        id,
        visuals::references::render_request(
            state,
            data.as_object().unwrap().clone(),
            &[reference],
            binding,
            None,
        ),
    )
    .await?;
    let asset = crate::dialog_visual_asset(&generated).map_err(upstream)?;
    let bytes = crate::fetch_generated_image_bytes(state, &asset.url)
        .await
        .map_err(upstream)?;
    let extension = crate::image_extension_from_bytes(&bytes)
        .ok_or_else(|| upstream("unsupported atlas image".into()))?;
    let world_id = id.to_owned();
    let store = state.world_store.clone();
    tokio::task::spawn_blocking(move || {
        store.save_atlas_art(&world_id, &saved.map, extension, &bytes)
    })
    .await
    .map_err(|e| internal(e.to_string()))?
    .map_err(|e| internal(e.to_string()))?
    .ok_or_else(|| {
        ImageServiceError::new(
            StatusCode::CONFLICT,
            "the world map changed while rendering",
        )
    })
}
