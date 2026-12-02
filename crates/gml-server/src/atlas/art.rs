use super::{error, reference, revision_conflict, stored, studio_response, MapQuery};
use crate::{image_debug, visuals, AppState, ImageServiceError};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use gml_llm::ModelBinding;
use gml_persistence::world_store::atlas::SavedAtlas;
use gml_prompts::{render_prompt, PromptId};
use gml_world::atlas::{AtlasSettings, SiteKind, WorldAtlas};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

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
    let key = cartographic_key(&saved.map, lore);
    let prompt = json!({
        "art_direction": lore["world_map_prompt_en"].as_str().unwrap_or_default(),
        "terrain": saved.map.biomes, "reference_key": key,
    })
    .to_string();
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
    let generated = image_debug::track(
        state,
        "world_atlas",
        id,
        visuals::references::render_atlas(
            state,
            binding,
            &prompt,
            &setting,
            &key,
            &reference,
            (width, height),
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

pub(super) fn settlement_lore(lore: &Value) -> BTreeMap<&'static str, Vec<&str>> {
    ["inhabitants", "cultures", "technologies", "power_centers"]
        .into_iter()
        .filter_map(|field| {
            let entries: Vec<_> = lore[field]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            (!entries.is_empty()).then_some((field, entries))
        })
        .collect()
}

fn cartographic_key(map: &WorldAtlas, lore: &Value) -> String {
    let terrain: Vec<_> = map
        .biomes
        .iter()
        .map(|b| json!([b.color, b.terrain, b.name]))
        .collect();
    let mut factions = Vec::new();
    for (index, faction) in map.factions.iter().enumerate() {
        let mut sites = map
            .sites
            .iter()
            .filter(|s| s.faction_id.as_ref() == Some(&faction.id))
            .peekable();
        if sites.peek().is_none() {
            continue;
        }
        let examples: Vec<_> = sites
            .filter(|s| s.kind == SiteKind::City)
            .take(4)
            .map(|s| {
                let [x, y] = reference::percent_position(&map.settings, s.hex());
                json!([s.name, x, y])
            })
            .collect();
        let [r, g, b] = reference::faction_color(index).0;
        factions.push(json!({
            "ink": format!("#{r:02X}{g:02X}{b:02X}"), "faction": faction.name,
            "culture": faction.culture, "architecture": faction.architecture, "cities": examples,
        }));
    }
    let public_lore = settlement_lore(lore);
    let landmarks: Vec<_> = map
        .sites
        .iter()
        .filter(|s| {
            matches!(
                s.kind,
                SiteKind::Temple | SiteKind::Ruin | SiteKind::Landmark | SiteKind::Forest
            )
        })
        .take(24)
        .map(|s| {
            let [x, y] = reference::percent_position(&map.settings, s.hex());
            json!([s.name, s.kind, x, y])
        })
        .collect();
    render_prompt(
        PromptId::VisualAtlasKey,
        json!({
            "terrain":json!(terrain).to_string(), "factions":json!(factions).to_string(),
            "landmarks":json!(landmarks).to_string(),
            "public_lore":(!public_lore.is_empty()).then(|| json!(public_lore).to_string()),
        }),
    )
    .expect("embedded cartographic reference key")
}
