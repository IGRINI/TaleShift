use std::{collections::BTreeMap, future::Future, pin::Pin};

use gml_agents::architect_map::{ArchitectMap, MapScope};
use gml_llm::ModelBinding;
use gml_persistence::{world_store::atlas::SavedAtlas, StoreError};
use gml_world::atlas::{AtlasGeneration, AtlasRegion, WorldAtlas};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::AppState;

pub(crate) mod sites;
mod staged;

pub(crate) struct WorldMapTools {
    app: AppState,
    world_id: String,
    binding: ModelBinding,
    scope: MapScope,
    initial_creation: bool,
    pub(crate) changed: bool,
    catalog_used: bool,
    art_handled: bool,
    pending_art: Option<WorldAtlas>,
    observed_revision: Option<String>,
    staged_sites: Option<staged::StagedSites>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Inspect,
    Illustrate,
    Generate(Options),
    Configure(Options),
}

#[derive(Deserialize)]
struct Options(Map<String, Value>);

impl Options {
    fn generation(self, current: &SavedAtlas, regenerate: bool) -> Result<AtlasGeneration, String> {
        let mut base = current.generation();
        if regenerate {
            base.seed = None;
        } else if self
            .0
            .get("settings")
            .and_then(Value::as_object)
            .is_some_and(|s| s.keys().any(|key| key != "km_per_hex"))
            || self.0.contains_key("seed")
        {
            return Err("Configure preserves the layout. Use generate for a new seed or dimensions. Established maps keep the same places.".into());
        }
        let recipe = base.with_options(&self.0)?;
        if !regenerate && !AtlasRegion::same_layout(&base.regions, &recipe.regions) {
            return Err("Use generate to add, remove, move or resize continents. Configure can edit the existing regions' names, biomes, factions and visual styles.".into());
        }
        Ok(recipe)
    }
}

fn region_biome_hexes(map: &WorldAtlas) -> BTreeMap<&str, BTreeMap<&str, usize>> {
    let mut counts = BTreeMap::<_, BTreeMap<_, usize>>::new();
    if !map.regions.is_empty() {
        for tile in &map.tiles {
            if let Some(region_id) = tile.region_id.as_deref() {
                *counts
                    .entry(region_id)
                    .or_default()
                    .entry(tile.biome_id())
                    .or_default() += 1;
            }
        }
    }
    counts
}

impl WorldMapTools {
    pub(crate) fn new(
        app: &AppState,
        world_id: &str,
        binding: &ModelBinding,
        scope: MapScope,
        initial_creation: bool,
    ) -> Self {
        Self {
            app: app.clone(),
            world_id: world_id.into(),
            binding: binding.clone(),
            scope,
            initial_creation,
            changed: false,
            catalog_used: false,
            art_handled: false,
            pending_art: None,
            observed_revision: None,
            staged_sites: None,
        }
    }

    async fn read(&self) -> Result<SavedAtlas, StoreError> {
        let store = self.app.world_store.clone();
        let id = self.world_id.clone();
        tokio::task::spawn_blocking(move || store.world_atlas(&id))
            .await
            .map_err(|why| StoreError::Other(why.to_string()))?
    }

    pub(crate) async fn finish(&self, world: &Value, initial_draw: bool) -> Result<(), String> {
        if self.images_enabled()
            && (self.pending_art.is_some() || (initial_draw && !self.art_handled))
        {
            let saved = self.read().await.map_err(|why| why.to_string())?;
            if saved.art.is_empty()
                && saved.illustrate
                && self.pending_art.as_ref().is_none_or(|before| {
                    before == &saved.map
                        || (!saved.custom_factions
                            && saved.map.matches_after_faction_update(before))
                })
            {
                self.schedule(&saved, world);
            }
        }
        Ok(())
    }

    fn schedule(&self, map: &SavedAtlas, world: &Value) {
        super::jobs::schedule(
            &self.app,
            &self.world_id,
            map,
            &self.binding,
            Some(world.clone()),
        );
    }

    async fn change(&mut self, options: Options, regenerate: bool) -> Result<SavedAtlas, String> {
        let current = self.read().await.map_err(|why| why.to_string())?;
        let recipe = options.generation(&current, regenerate)?;
        let base = current.revision();
        if self
            .observed_revision
            .as_ref()
            .is_some_and(|seen| seen != &base)
        {
            return Err("The world map changed. Inspect it again before editing.".into());
        }
        let starter = self.initial_creation && !self.changed && !self.catalog_used;
        let id = self.world_id.clone();
        let store = self.app.world_store.clone();
        let saved = tokio::task::spawn_blocking(move || {
            if regenerate {
                store.generate_architect_atlas(&id, recipe, &base, starter)
            } else {
                if recipe == current.generation() {
                    return Ok(current);
                }
                store.update_world_with_atlas_revision(
                    &id,
                    json!({"atlas_generation":recipe}),
                    Some(&base),
                )?;
                store.world_atlas(&id)
            }
        })
        .await
        .map_err(|why| why.to_string())?
        .map_err(|why| why.to_string())?;
        self.changed = true;
        self.art_handled = true;
        self.pending_art = (saved.illustrate && saved.art.is_empty() && self.images_enabled())
            .then(|| saved.map.clone());
        Ok(saved)
    }

    async fn apply(&mut self, args: &Map<String, Value>, draft: &Value) -> Result<Value, String> {
        match args.get("action").and_then(Value::as_str) {
            Some("search" | "create_site" | "update_site") => return self.site_action(args).await,
            Some("inspect")
                if self.scope != MapScope::World
                    || args.contains_key("place_id")
                    || args.contains_key("center") =>
            {
                return self.site_action(args).await;
            }
            _ if self.scope != MapScope::World => {
                return Err(
                    "Use search, inspect, create_site or update_site with this world's places."
                        .into(),
                )
            }
            _ => {}
        }
        let action: Action =
            serde_json::from_value(Value::Object(args.clone())).map_err(|why| why.to_string())?;
        let saved = match action {
            Action::Inspect => self.read().await.map_err(|why| why.to_string())?,
            Action::Illustrate => {
                if !self.images_enabled() {
                    return Err("Image generation is disabled in Settings.".into());
                }
                let saved = self.read().await.map_err(|why| why.to_string())?;
                self.schedule(&saved, draft);
                self.art_handled = true;
                self.pending_art = None;
                saved
            }
            Action::Generate(options) => self.change(options, true).await?,
            Action::Configure(options) => self.change(options, false).await?,
        };
        self.observed_revision = Some(saved.revision());
        let illustration = if self
            .pending_art
            .as_ref()
            .is_some_and(|map| *map == saved.map)
        {
            json!({"status":"scheduled_after_turn", "detail":"The image job starts after the architect finishes this turn, using the final world lore."})
        } else {
            super::jobs::status(&self.app, &self.world_id, &saved)
        };
        Ok(json!({
            "world_id":self.world_id, "initial_creation":self.initial_creation, "seed":saved.map.seed, "settings":saved.map.settings,
            "auto_illustrate":saved.illustrate,
            "biomes":saved.map.biomes, "tiles":saved.map.tiles.len(), "sites":saved.map.sites.len(),
            "regions":saved.map.regions, "region_biome_hexes":region_biome_hexes(&saved.map),
            "factions":saved.map.factions, "road_segments":saved.map.geography.roads.len(),
            "bridges":saved.map.geography.bridges.len(),
            "river_segments":saved.map.geography.rivers.len(), "lake_hexes":saved.map.geography.lakes.len(),
            "small_island_hexes":saved.map.geography.islands.len(),
            "illustration":illustration,
            "art_url":super::illustration::url(&self.world_id, None, &saved.art, &super::MapQuery::default()),
        }))
    }
}

impl ArchitectMap for WorldMapTools {
    fn scope(&self) -> MapScope {
        self.scope
    }

    fn images_enabled(&self) -> bool {
        crate::image_generation_enabled(&self.app)
    }

    fn validate_sites<'a>(
        &'a mut self,
        ids: &'a [&'a str],
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            if self.scope != MapScope::World {
                return self.staged_map().await?.validate(ids);
            }
            self.catalog_used |= !ids.is_empty();
            let saved = self.read().await.map_err(|why| why.to_string())?;
            for id in ids {
                if saved.map.site(id).is_none() {
                    return Err(format!("Unknown atlas place_id {id}. Search the map or create the required site before using its returned place_id."));
                }
            }
            Ok(())
        })
    }

    fn execute<'a>(
        &'a mut self,
        args: &'a Map<String, Value>,
        draft: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(self.apply(args, draft))
    }
}
