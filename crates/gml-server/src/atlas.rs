mod art;
mod illustration;
mod reference;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use gml_persistence::world_store::atlas::SavedAtlas;
use gml_persistence::{StoreError, WorldStore};
use gml_world::atlas::{AtlasDiscovery, AtlasEdits, AtlasHex, AtlasSettings, SiteKind, WorldAtlas};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{json_response, ok_json, with_chat, AppState};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/worlds/{id}/atlas", get(studio))
        .route("/worlds/{id}/atlas/edit", post(edit))
        .route("/worlds/{id}/atlas/regenerate", post(regenerate))
        .route("/worlds/{id}/atlas/art", post(art::generate))
        .route("/worlds/{id}/atlas/illustration", get(illustration::studio))
        .route(
            "/chats/{id}/atlas/illustration",
            get(illustration::campaign),
        )
        .route("/chats/{id}/atlas", get(campaign))
}

fn error(status: StatusCode, message: impl ToString) -> Response {
    json_response(status, &json!({"ok":false,"error":message.to_string()}))
}

fn revision_conflict() -> Response {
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

fn studio_response(id: &str, saved: &SavedAtlas, query: &MapQuery) -> Result<Value, String> {
    let map = &saved.map;
    let discovery = studio_discovery(map, query)?;
    let fog = query.fog.unwrap_or(false);
    let dungeon_fog = query.dungeon_fog.unwrap_or(false);
    let mut result = json!({
        "ok":true, "atlas":map.view(&discovery, fog, dungeon_fog),
        "seed":map.seed, "settings":map.settings,
        "art_url":illustration::url(id, None, &saved.art, query)
    });
    if !fog && !dungeon_fog {
        result["revision"] = json!(saved.revision());
    }
    Ok(result)
}

async fn studio(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<MapQuery>,
) -> Result<Response, Response> {
    let view = stored(&state, move |store| {
        studio_response(&id, &store.world_atlas(&id)?, &query).map_err(StoreError::Payload)
    })
    .await?;
    Ok(ok_json(&view))
}

#[derive(Deserialize)]
struct GenerateRequest {
    seed: Option<u32>,
    settings: AtlasSettings,
    base_revision: Option<String>,
}

async fn regenerate(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<GenerateRequest>,
) -> Result<Response, Response> {
    let seed = request
        .seed
        .unwrap_or_else(|| uuid::Uuid::new_v4().as_u128() as u32);
    let view = stored(&state, move |store| {
        let saved = store.regenerate_atlas_if_current(
            &id,
            seed,
            request.settings,
            request.base_revision.as_deref(),
        )?;
        changed_view(&id, saved)
    })
    .await?;
    view.as_ref().map(ok_json).ok_or_else(revision_conflict)
}

fn changed_view(id: &str, saved: Option<SavedAtlas>) -> Result<Option<Value>, StoreError> {
    saved
        .map(|atlas| studio_response(id, &atlas, &MapQuery::default()))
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
    let view = stored(&state, move |store| {
        let saved = store.edit_atlas(&id, &request.base_revision, request.edits)?;
        changed_view(&id, saved)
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
    let view = with_chat(&state, id.clone(), move |rt| {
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
