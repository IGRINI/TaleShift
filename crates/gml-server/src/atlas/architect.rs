use std::{future::Future, pin::Pin};

use gml_agents::architect_map::ArchitectMap;
use gml_llm::ModelBinding;
use gml_persistence::{world_store::atlas::SavedAtlas, StoreError};
use gml_world::atlas::{AtlasBiome, AtlasFaction, WorldAtlas};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::AppState;

pub(crate) struct WorldMapTools {
    app: AppState,
    world_id: String,
    binding: ModelBinding,
    initial_creation: bool,
    pub(crate) changed: bool,
    art_handled: bool,
    pending_art: Option<WorldAtlas>,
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
#[serde(deny_unknown_fields)]
struct Options {
    seed: Option<u32>,
    #[serde(default)]
    settings: Map<String, Value>,
    biomes: Option<Vec<AtlasBiome>>,
    factions: Option<Vec<AtlasFaction>>,
    illustrate: Option<bool>,
}

impl WorldMapTools {
    pub(crate) fn new(
        app: &AppState,
        world_id: &str,
        binding: &ModelBinding,
        initial_creation: bool,
    ) -> Self {
        Self {
            app: app.clone(),
            world_id: world_id.into(),
            binding: binding.clone(),
            initial_creation,
            changed: false,
            art_handled: false,
            pending_art: None,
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
        let current = match self.read().await {
            Ok(saved) => Some(saved),
            Err(StoreError::Payload(_)) if regenerate => None,
            Err(why) => return Err(why.to_string()),
        };
        let mut recipe = current
            .as_ref()
            .map(SavedAtlas::generation)
            .unwrap_or_default();
        if !regenerate {
            if options.settings.keys().any(|key| key != "km_per_hex") || options.seed.is_some() {
                return Err("Configure preserves the layout. Use generate for a new seed, dimensions or distribution.".into());
            }
        } else {
            recipe.seed = options.seed;
        }
        let mut merged = serde_json::to_value(recipe.settings).map_err(|why| why.to_string())?;
        merged.as_object_mut().unwrap().extend(options.settings);
        recipe.settings = serde_json::from_value(merged).map_err(|why| why.to_string())?;
        if let Some(biomes) = options.biomes {
            recipe.biomes = biomes;
        }
        if options.factions.is_some() {
            recipe.factions = options.factions;
        }
        if let Some(illustrate) = options.illustrate {
            recipe.illustrate = illustrate;
        }
        recipe.validate()?;
        let base = current.as_ref().map(SavedAtlas::revision);
        let id = self.world_id.clone();
        let store = self.app.world_store.clone();
        let saved = tokio::task::spawn_blocking(move || {
            if regenerate {
                store
                    .generate_atlas(&id, &recipe, base.as_deref())?
                    .ok_or(StoreError::AtlasChanged)
            } else {
                if let Some(saved) = current.filter(|saved| recipe == saved.generation()) {
                    return Ok(saved);
                }
                store.update_world_with_atlas_revision(
                    &id,
                    json!({"atlas_generation":recipe}),
                    base.as_deref(),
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
    fn images_enabled(&self) -> bool {
        crate::image_generation_enabled(&self.app)
    }

    fn execute<'a>(
        &'a mut self,
        args: &'a Map<String, Value>,
        draft: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(self.apply(args, draft))
    }
}
