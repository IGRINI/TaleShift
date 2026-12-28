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
use axum::Router;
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
}

pub(super) fn campaign_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/chats/{id}/atlas/illustration",
            get(illustration::campaign),
        )
        .route("/chats/{id}/atlas", get(campaign))
        .route("/chats/{id}/atlas/travel", get(travel_preview))
}

#[derive(Deserialize)]
struct TravelPreview {
    x: u16,
    y: u16,
    mode: Option<String>,
}

async fn travel_preview(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TravelPreview>,
) -> Result<Response, Response> {
    let view = with_cached_chat(&state, id, move |rt| {
        let world = &rt.session.world;
        let canon = &world.world_canon;
        let destination = AtlasHex { x: query.x, y: query.y };
        let mode = query.mode.as_deref().unwrap_or("walk");
        let mut preview = match world.plan_atlas_mode(destination, mode) {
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
        let landings = world.atlas_landings_for(destination, Some(mode));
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
        let world = state.world_store.get_world(id).map_err(|e| e.to_string())?;
        let lore = serde_json::from_value(world["world_lore"].clone()).unwrap_or_default();
        let locale = world["atlas_content_locale"]
            .as_str()
            .or_else(|| world["response_language"].as_str())
            .map(gml_types::ContentLocale::from_language_tag)
            .unwrap_or_else(|| crate::response_content_locale(state));
        let (politics, estates) = gml_world::WorldCanon::founding_map(map, &view, lore, locale);
        result["politics"] = politics;
        result["estates"] = json!(estates);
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

async fn regenerate() -> Response {
    error(StatusCode::GONE, "Manual map regeneration is disabled. Ask the world architect to change the layout while keeping existing places.")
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
        let mut view = atlas.view(&canon.atlas_discovery, fog, dungeon_fog);
        if fog {
            let learned: Vec<_> = atlas
                .factions
                .iter()
                .filter(|f| {
                    canon.recognizes_government(&f.id)
                        && !view.factions.iter().any(|known| known.id == f.id)
                })
                .cloned()
                .collect();
            if !learned.is_empty() {
                view.states
                    .extend(atlas.visible_states(&view.tiles, &learned));
            }
        }
        Ok::<_, &str>(json!({
            "ok":true, "atlas":view, "reputation":world.player_reputation(),
            "politics":world.player_politics(), "estates":canon.atlas_estates(&view),
            "current_hex":canon.atlas_hex_for_place(&canon.player_place_id),
            "art_url":image,
        }))
    })
    .await?
    .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(ok_json(&view))
}
