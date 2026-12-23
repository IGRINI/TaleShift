use gml_agents::architect_map::MapScope;
use gml_world::atlas::{
    AtlasEdits, AtlasHex, AtlasSite, AtlasSiteChange, AtlasSiteQuery, WorldAtlas,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::WorldMapTools;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum SiteAction {
    Search {
        #[serde(flatten)]
        filters: AtlasSiteQuery,
        center: Option<AtlasHex>,
        #[serde(default)]
        offset: usize,
    },
    Inspect {
        place_id: Option<String>,
        center: Option<AtlasHex>,
    },
    CreateSite {
        change: AtlasSiteChange,
    },
    UpdateSite {
        change: AtlasSiteChange,
    },
}

pub(crate) enum SiteResult {
    Read(Value),
    Edit { edits: AtlasEdits, place_id: String },
}

pub(crate) fn plan(
    args: &Map<String, Value>,
    map: &WorldAtlas,
    scope: MapScope,
    world_id: Option<&str>,
) -> Result<SiteResult, String> {
    let action: SiteAction =
        serde_json::from_value(Value::Object(args.clone())).map_err(|why| why.to_string())?;
    let result = match action {
        SiteAction::Search {
            filters,
            center,
            offset,
        } => {
            if center.is_some_and(|hex| map.tile(hex).is_none()) {
                return Err("Center lies outside the map".into());
            }
            let matches = map.matching_sites(&filters, center);
            let rows = matches.iter().skip(offset).take(16).map(|site| {
                    json!({"place_id":site.place_id,"name":site.name,"kind":site.kind,"hex":site.hex(),
                        "faction":map.faction_for(site),"building_count":site.buildings.len(),
                        "region_id":map.tile(site.hex()).and_then(|tile| tile.region_id.as_ref()),
                        "seaport":map.is_seaport(site), "hex_steps":center.map(|from| from.distance(site.hex()))})
                }).collect::<Vec<_>>();
            json!({"sites":rows, "total":matches.len(), "km_per_hex":map.settings.km_per_hex})
        }
        SiteAction::Inspect { place_id, center } => match (place_id, center) {
            (Some(id), None) => {
                let site = map
                    .site(&id)
                    .ok_or("Unknown place_id. Search the world map.")?;
                inspect_hex(map, scope, site.hex(), Some(site))?
            }
            (None, Some(hex)) => {
                inspect_hex(map, scope, hex, map.sites.iter().find(|s| s.hex() == hex))?
            }
            (None, None) => {
                let regions = map
                    .regions
                    .iter()
                    .map(|r| json!({"id":r.id,"name":r.name}))
                    .collect::<Vec<_>>();
                json!({"world_id":world_id, "width":map.settings.width, "height":map.settings.height,
                        "sites":map.sites.len(), "factions":map.factions, "regions":regions,"km_per_hex":map.settings.km_per_hex})
            }
            (Some(_), Some(_)) => return Err("Inspect either a place_id or a center hex.".into()),
        },
        SiteAction::CreateSite { change } => return change_site(scope, map, change, true),
        SiteAction::UpdateSite { change } => return change_site(scope, map, change, false),
    };
    Ok(SiteResult::Read(result))
}

fn inspect_hex(
    map: &WorldAtlas,
    scope: MapScope,
    hex: AtlasHex,
    site: Option<&AtlasSite>,
) -> Result<Value, String> {
    let tile = map.tile(hex).ok_or("Hex lies outside the map")?;
    let site_details = site.map(|site| {
            if scope == MapScope::Character {
                json!({"place_id":site.place_id,"name":site.name,"kind":site.kind,"x":site.x,"y":site.y,
                    "faction_id":site.faction_id,"buildings":site.buildings,"description":site.description})
            } else {
                json!(site)
            }
        });
    Ok(
        json!({"tile":tile,"site":site_details,"faction":site.and_then(|s| map.faction_for(s)),
            "geography":map.local_geography(hex),"biome":map.biome_at(hex),
            "region":map.region_at(hex).map(|r| json!({"id":r.id,"name":r.name})),
            "seaport":site.is_some_and(|s| map.is_seaport(s)),"km_per_hex":map.settings.km_per_hex}),
    )
}

fn change_site(
    scope: MapScope,
    map: &WorldAtlas,
    change: AtlasSiteChange,
    create: bool,
) -> Result<SiteResult, String> {
    if scope == MapScope::Character && change.add_note.is_some() {
        return Err("The character architect can author public site descriptions.".into());
    }
    let (edits, place_id) = map.site_edits(create, change)?;
    Ok(SiteResult::Edit { edits, place_id })
}

pub(crate) fn edited_site(
    map: &WorldAtlas,
    scope: MapScope,
    place_id: &str,
) -> Result<Value, String> {
    let site = map.site(place_id).ok_or("The edited site is missing")?;
    let mut result = inspect_hex(map, scope, site.hex(), Some(site))?;
    result["place_id"] = json!(place_id);
    Ok(result)
}

impl WorldMapTools {
    pub(super) async fn site_action(&mut self, args: &Map<String, Value>) -> Result<Value, String> {
        if self.scope != MapScope::World {
            let scope = self.scope;
            let world_id = self.world_id.clone();
            return self.staged_map().await?.apply(args, scope, &world_id);
        }
        let before = self.read().await.map_err(|why| why.to_string())?;
        self.catalog_used = true;
        let revision = before.revision();
        let (edits, place_id) = match plan(args, &before.map, self.scope, Some(&self.world_id))? {
            SiteResult::Read(result) => {
                self.observed_revision = Some(revision);
                return Ok(result);
            }
            SiteResult::Edit { edits, place_id } => (edits, place_id),
        };
        if self
            .observed_revision
            .as_ref()
            .is_some_and(|seen| seen != &revision)
        {
            return Err("The world map changed. Search or inspect it again before editing.".into());
        }
        let store = self.app.world_store.clone();
        let world_id = self.world_id.clone();
        let saved =
            tokio::task::spawn_blocking(move || store.edit_atlas(&world_id, &revision, edits))
                .await
                .map_err(|why| why.to_string())?
                .map_err(|why| why.to_string())?
                .ok_or("The world map changed. Search or inspect it again before editing.")?;
        self.observed_revision = Some(saved.revision());
        self.changed |= saved.map != before.map;
        if self.pending_art.is_some() {
            self.pending_art =
                (saved.illustrate && saved.art.is_empty()).then(|| saved.map.clone());
        }
        edited_site(&saved.map, self.scope, &place_id)
    }
}
