use super::{error, reference, stored, studio_discovery, MapQuery};
use crate::{with_cached_chat, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use gml_persistence::{StoreError, WorldStore};
use gml_world::atlas::{AtlasDiscovery, AtlasHex, AtlasSettings, SiteKind, WorldAtlas};
use gml_world::World;

pub(super) fn url(world: &str, chat: Option<&str>, name: &str, query: &MapQuery) -> String {
    if name.is_empty() {
        return String::new();
    }
    let fog = query.fog.unwrap_or(chat.is_some());
    let dungeon_fog = query.dungeon_fog.unwrap_or(chat.is_some());
    if !fog && !dungeon_fog {
        return format!("/world-assets/{world}/{name}");
    }
    let owner = match chat {
        Some(id) => format!("chats/{}", urlencoding::encode(id)),
        None => format!("worlds/{world}"),
    };
    let mut path = format!("/{owner}/atlas/illustration?fog={fog}&dungeon_fog={dungeon_fog}");
    if chat.is_none() {
        if let (Some(x), Some(y)) = (query.preview_x, query.preview_y) {
            path.push_str(&format!("&preview_x={x}&preview_y={y}"));
        }
        if let Some(site) = &query.preview_site {
            path.push_str("&preview_site=");
            path.push_str(&urlencoding::encode(site));
        }
    }
    path
}

pub(super) fn campaign_art(
    store: &WorldStore,
    world: &World,
    atlas: &WorldAtlas,
) -> Option<(String, String)> {
    let id = &world.world_ref.as_ref()?.id;
    let name = store.campaign_atlas_art(id, atlas).ok()??;
    Some((id.clone(), name))
}

struct ImageMask {
    world: String,
    name: String,
    settings: AtlasSettings,
    visible: Vec<AtlasHex>,
}

impl ImageMask {
    fn new(
        world: String,
        name: String,
        map: &WorldAtlas,
        discovery: &AtlasDiscovery,
        fog: bool,
    ) -> Self {
        let visible = if !fog {
            map.tiles.iter().map(|t| t.hex()).collect()
        } else if map
            .sites
            .iter()
            .filter(|s| s.kind != SiteKind::Dungeon)
            .all(|s| discovery.known_sites.contains(&s.place_id))
        {
            discovery
                .known_tiles
                .union(&discovery.visited_tiles)
                .copied()
                .collect()
        } else {
            map.sites
                .iter()
                .filter(|s| discovery.known_sites.contains(&s.place_id))
                .map(|s| s.hex())
                .filter(|hex| {
                    discovery.known_tiles.contains(hex) || discovery.visited_tiles.contains(hex)
                })
                .collect()
        };
        Self {
            world,
            name,
            settings: map.settings,
            visible,
        }
    }

    async fn render(self, state: &AppState) -> Result<Response, Response> {
        if self.name.is_empty() {
            return Err(error(StatusCode::NOT_FOUND, "no atlas illustration"));
        }
        let png = stored(state, move |store| {
            let Some(bytes) = store.read_asset(&self.world, &self.name)? else {
                return Ok(None);
            };
            reference::masked_art(&bytes, &self.settings, &self.visible)
                .map(Some)
                .map_err(StoreError::Payload)
        })
        .await?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no atlas illustration"))?;
        Ok((
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "private, no-store"),
            ],
            png,
        )
            .into_response())
    }
}

pub(super) async fn studio(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<MapQuery>,
) -> Result<Response, Response> {
    let mask = stored(&state, move |store| {
        let saved = store.world_atlas(&id)?;
        let knowledge = studio_discovery(&saved.map, &query).map_err(StoreError::Payload)?;
        Ok(ImageMask::new(
            id,
            saved.art,
            &saved.map,
            &knowledge,
            query.fog.unwrap_or(false),
        ))
    })
    .await?;
    mask.render(&state).await
}

pub(super) async fn campaign(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<MapQuery>,
) -> Result<Response, Response> {
    let store = state.world_store.clone();
    let mask = with_cached_chat(&state, id, move |rt| {
        let world = &rt.session.world;
        let canon = &world.world_canon;
        let atlas = canon.atlas.as_ref()?;
        let (world_id, name) = campaign_art(&store, world, atlas)?;
        Some(ImageMask::new(
            world_id,
            name,
            atlas,
            &canon.atlas_discovery,
            query.fog.unwrap_or(true),
        ))
    })
    .await?
    .ok_or_else(|| error(StatusCode::NOT_FOUND, "no atlas illustration"))?;
    mask.render(&state).await
}
