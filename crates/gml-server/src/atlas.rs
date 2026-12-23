pub(crate) mod architect;
pub(crate) mod art;
pub(crate) mod brief;
mod illustration;
pub(crate) mod jobs;
mod reference;
mod upload;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use gml_persistence::world_store::atlas::SavedAtlas;
use gml_persistence::{StoreError, WorldStore};
use gml_world::atlas::{AtlasDiscovery, AtlasEdits, AtlasHex, SiteKind, WorldAtlas};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{json_response, ok_json, with_cached_chat, AppState};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/worlds/{id}/atlas", get(studio))
        .route("/worlds/{id}/atlas/edit", post(edit))
        .route("/worlds/{id}/atlas/regenerate", post(regenerate))
        .route(
            "/worlds/{id}/atlas/art",
            put(upload::put)
                .layer(DefaultBodyLimit::max(upload::MAX_BYTES))
                .post(art::generate),
        )
        .route("/worlds/{id}/atlas/art/export", post(art::export))
        .route("/worlds/{id}/atlas/reference.png", get(reference::studio))
        .route("/worlds/{id}/atlas/illustration", get(illustration::studio))
        .route(
            "/chats/{id}/atlas/illustration",
            get(illustration::campaign),
        )
        .route("/chats/{id}/atlas", get(campaign))
        .route("/chats/{id}/atlas/travel", get(travel_preview))
}

async fn travel_preview(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(destination): Query<AtlasHex>,
) -> Result<Response, Response> {
    let view = with_cached_chat(&state, id, move |rt| {
        let world = &rt.session.world;
        let canon = &world.world_canon;
        let mut preview = match world.plan_atlas_trip(destination) {
            Ok(trip) => json!({"ok":true,"trip":trip}),
            Err(reason) => {
                let gate = canon
                    .atlas_hex_for_place(&canon.player_place_id)
                    .and_then(|hex| canon.atlas_gateway(hex))
                    .and_then(|id| canon.place(id))
                    .map(|p| json!({"id":p.place_id,"title":p.name}));
                json!({"ok":true,"unavailable":reason,"gateway":gate})
            }
        };
        let landings = world.atlas_landings(destination);
        if !landings.is_empty() || preview["trip"].is_object() || matches!(preview["unavailable"].as_str(), Some("gateway" | "no_route")) {
            preview["landings"] = json!(landings);
            let site = canon.atlas.as_ref().and_then(|atlas| atlas.sites.iter().find(|site| {
                site.hex() == destination && canon.atlas_discovery.known_sites.contains(&site.place_id)
            }));
            preview["plan"] = json!({"origin":canon.player_place_id,"destination":destination,"site":site.map(|s| &s.name)});
        }
        preview
    })
    .await?;
    Ok(ok_json(&view))
}

pub(super) async fn saved_world_response(
    state: &AppState,
    world: Value,
    worlds: Vec<Value>,
    request: &serde_json::Map<String, Value>,
    draw_if_missing: bool,
) -> Response {
    let id = world["id"].as_str().unwrap_or_default().to_owned();
    let source_id = id.clone();
    let saved = stored(state, move |store| store.world_atlas(&source_id)).await;
    let status = match saved {
        Ok(saved)
            if draw_if_missing
                && saved.illustrate
                && saved.art.is_empty()
                && crate::image_generation_enabled(state) =>
        {
            match crate::requested_binding(state, request, &state.store.new_history_binding()) {
                Ok(binding) => {
                    jobs::schedule(state, &id, &saved, &binding, Some(world.clone()));
                    jobs::status(state, &id, &saved)
                }
                Err(message) => json!({"status":"failed","error":message}),
            }
        }
        Ok(saved) => jobs::status(state, &id, &saved),
        Err(_) => json!({"status":"failed","error":"Could not read the world map"}),
    };
    ok_json(&json!({"ok":true,"world":world,"worlds":worlds,"art_status":status}))
}

fn error(status: StatusCode, message: impl ToString) -> Response {
    json_response(status, &json!({"ok":false,"error":message.to_string()}))
}

pub(super) fn revision_conflict() -> Response {
    json_response(
        StatusCode::CONFLICT,
        &json!({
            "ok": false, "code": "atlas_revision_conflict", "error": "The world map has changed"
        }),
    )
}

async fn stored<T: Send + 'static>(
    state: &AppState,
    action: impl FnOnce(&WorldStore) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, Response> {
    let store = state.world_store.clone();
    tokio::task::spawn_blocking(move || action(&store))
        .await
        .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .map_err(|e| {
            let status = match e {
                StoreError::Payload(_) => StatusCode::BAD_REQUEST,
                StoreError::WorldNotFound(_) => StatusCode::NOT_FOUND,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            error(status, e)
        })
}

#[derive(Default, Deserialize)]
struct MapQuery {
    summary: Option<bool>,
    fog: Option<bool>,
    dungeon_fog: Option<bool>,
    preview_x: Option<u16>,
    preview_y: Option<u16>,
    preview_site: Option<String>,
}

fn studio_discovery(map: &WorldAtlas, query: &MapQuery) -> Result<AtlasDiscovery, String> {
    let mut discovery = AtlasDiscovery::default();
    let start = map
        .sites
        .iter()
        .find(|site| matches!(site.kind, SiteKind::City | SiteKind::Village));
    let center = match (query.preview_x, query.preview_y) {
        (None, None) => {
            if let Some(site) = start {
                discovery.visit_site(map, &site.place_id);
            }
            start.map(|s| s.hex()).unwrap_or_else(|| map.start_hex())
        }
        (Some(x), Some(y)) if x < map.settings.width && y < map.settings.height => {
            AtlasHex { x, y }
        }
        _ => return Err("invalid preview coordinates".into()),
    };
    if query.fog == Some(true) || query.dungeon_fog == Some(true) {
        for tile in &map.tiles {
            if center.distance(tile.hex()) <= 2 {
                discovery.learn_tile(map, tile.hex());
            }
        }
        if let Some(id) = &query.preview_site {
            if map.site(id).is_none() {
                return Err("unknown preview site".into());
            }
            discovery.learn_site(map, id);
        }
    }
    Ok(discovery)
}

fn studio_response(
    state: &AppState,
    id: &str,
    saved: &SavedAtlas,
    query: &MapQuery,
) -> Result<Value, String> {
    let map = &saved.map;
    let fog = query.fog.unwrap_or(false);
    let dungeon_fog = query.dungeon_fog.unwrap_or(false);
    let mut result = json!({
        "ok":true, "biomes":map.biomes, "illustrate":saved.illustrate, "art_status":jobs::status(state,id,saved),
        "seed":map.seed, "settings":map.settings, "revision":saved.revision(),
        "art_url":illustration::url(id, None, &saved.art, query)
    });
    if !fog {
        result["factions"] = json!(map.factions);
        result["custom_factions"] = json!(saved.custom_factions);
        result["regions"] = json!(map.regions);
    }
    if query.summary != Some(true) {
        let discovery = studio_discovery(map, query)?;
        let mut view = map.view(&discovery, fog, dungeon_fog);
        if !fog && !dungeon_fog {
            view.sites.clone_from(&map.sites);
        }
        result["atlas"] = json!(view);
    }
    Ok(result)
}

async fn studio(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<MapQuery>,
) -> Result<Response, Response> {
    let app = state.clone();
    let view = stored(&state, move |store| {
        let saved = store.world_atlas(&id)?;
        studio_response(&app, &id, &saved, &query).map_err(StoreError::Payload)
    })
    .await?;
    Ok(ok_json(&view))
}

#[derive(Deserialize)]
struct GenerateRequest {
    seed: Option<u32>,
    base_revision: Option<String>,
    connector_id: Option<String>,
    model_id: Option<String>,
    art_direction: Option<String>,
    #[serde(flatten)]
    options: serde_json::Map<String, Value>,
}

async fn regenerate(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<GenerateRequest>,
) -> Result<Response, Response> {
    let seed = request
        .seed
        .unwrap_or_else(|| uuid::Uuid::new_v4().as_u128() as u32);
    let binding_fields = json!({"connector_id":request.connector_id,"model_id":request.model_id});
    let binding = crate::requested_binding(
        &state,
        binding_fields.as_object().unwrap(),
        &state.store.new_history_binding(),
    )
    .map_err(|e| error(StatusCode::BAD_REQUEST, e))?;
    let world_id = id.clone();
    let saved = stored(&state, move |store| {
        let previous = store.world_atlas(&world_id).ok();
        let revision = request
            .base_revision
            .or_else(|| previous.as_ref().map(SavedAtlas::revision));
        let base = previous.map(|s| s.generation()).unwrap_or_default();
        let mut plan = base
            .with_options(&request.options)
            .map_err(StoreError::Payload)?;
        plan.seed = Some(seed);
        store.generate_atlas(&world_id, &plan, revision.as_deref())
    })
    .await?
    .ok_or_else(revision_conflict)?;
    if saved.illustrate && crate::image_generation_enabled(&state) {
        let world = if let Some(direction) = request.art_direction {
            let world_id = id.clone();
            let mut row = stored(&state, move |store| store.get_world(&world_id)).await?;
            row["world_lore"]["world_map_prompt_en"] = json!(direction);
            Some(row)
        } else {
            None
        };
        jobs::schedule(&state, &id, &saved, &binding, world);
    }
    let view = studio_response(&state, &id, &saved, &MapQuery::default())
        .map_err(|e| error(StatusCode::BAD_REQUEST, e))?;
    Ok(ok_json(&view))
}

fn changed_view(
    state: &AppState,
    id: &str,
    saved: Option<SavedAtlas>,
) -> Result<Option<Value>, StoreError> {
    saved
        .map(|atlas| studio_response(state, id, &atlas, &MapQuery::default()))
        .transpose()
        .map_err(StoreError::Payload)
}

#[derive(Deserialize)]
struct EditRequest {
    base_revision: String,
    #[serde(flatten)]
    edits: AtlasEdits,
}

async fn edit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: bytes::Bytes,
) -> Result<Response, Response> {
    let request: EditRequest =
        serde_json::from_slice(&body).map_err(|why| error(StatusCode::BAD_REQUEST, why))?;
    let app = state.clone();
    let view = stored(&state, move |store| {
        let saved = store.edit_atlas(&id, &request.base_revision, request.edits)?;
        changed_view(&app, &id, saved)
    })
    .await?;
    view.as_ref().map(ok_json).ok_or_else(revision_conflict)
}

async fn campaign(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<MapQuery>,
) -> Result<Response, Response> {
    let fog = query.fog.unwrap_or(true);
    let dungeon_fog = query.dungeon_fog.unwrap_or(true);
    let store = state.world_store.clone();
    let view = with_cached_chat(&state, id.clone(), move |rt| {
        let world = &rt.session.world;
        let canon = &world.world_canon;
        let atlas = canon.atlas.as_ref().ok_or("campaign map unavailable")?;
        let image = illustration::campaign_art(&store, world, atlas)
            .map(|(world_id, name)| illustration::url(&world_id, Some(&id), &name, &query))
            .unwrap_or_default();
        Ok::<_, &str>(json!({
            "ok":true, "atlas":atlas.view(&canon.atlas_discovery, fog, dungeon_fog),
            "current_hex":canon.atlas_hex_for_place(&canon.player_place_id),
            "art_url":image,
        }))
    })
    .await?
    .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(ok_json(&view))
}
