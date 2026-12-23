use super::{now_timestamp, token_urlsafe, StoreError, WorldEnvelope, WorldStore};
use gml_types::ContentLocale;
use gml_world::atlas::{factions_for_lore, AtlasEdits, AtlasFaction, AtlasGeneration, WorldAtlas};
use gml_world::canon::ids::hash_parts;
use gml_world::{World, WorldLore};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{btree_map::Entry, BTreeMap};

#[derive(Serialize, Deserialize)]
pub struct SavedAtlas {
    pub map: WorldAtlas,
    #[serde(default)]
    pub art: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub upload_revision: String,
    #[serde(default = "enabled")]
    pub illustrate: bool,
    #[serde(default)]
    pub custom_factions: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    campaign_art: BTreeMap<String, String>,
}

enum ArtTarget<'a> {
    Revision(&'a str),
    Cartography {
        map: &'a WorldAtlas,
        upload_revision: Option<&'a str>,
    },
}

fn enabled() -> bool {
    true
}

fn map_seed(identity: &str) -> u32 {
    hash_parts(&["world_atlas", identity]) as u32
}

pub(crate) fn default_campaign_atlas(world: &World) -> Result<WorldAtlas, StoreError> {
    let identity = world
        .world_ref
        .as_ref()
        .map(|r| r.id.clone())
        .unwrap_or_else(|| {
            if world.world_canon.world_seed.is_empty() {
                world.dice_seed.to_string()
            } else {
                world.world_canon.world_seed.clone()
            }
        });
    let canon = &world.world_canon;
    AtlasGeneration {
        factions: Some(factions_for_lore(&canon.world_lore, canon.content_locale)),
        ..Default::default()
    }
    .build(map_seed(&identity), canon.content_locale, None)
    .map_err(StoreError::Payload)
}

fn atlas_locale(payload: &Value) -> ContentLocale {
    let language = payload["atlas_content_locale"]
        .as_str()
        .or_else(|| payload["response_language"].as_str())
        .unwrap_or("en");
    ContentLocale::from_language_tag(language)
}

fn setting_factions(payload: &Value) -> Vec<AtlasFaction> {
    let mut lore: WorldLore =
        serde_json::from_value(payload["world_lore"].clone()).unwrap_or_default();
    if lore.genre.is_empty() {
        lore.genre = payload["genre"].as_str().unwrap_or_default().into();
    }
    if lore.public_premise.is_empty() {
        lore.public_premise = payload["public_premise"]
            .as_str()
            .unwrap_or_default()
            .into();
    }
    factions_for_lore(&lore, atlas_locale(payload))
}

pub(super) fn configured_record(
    id: &str,
    payload: &mut Value,
    previous: Option<Value>,
    read_recipe: bool,
) -> Result<Value, StoreError> {
    let raw = payload.get("atlas_generation").filter(|_| read_recipe);
    let prior = previous
        .filter(|v| !v.is_null())
        .map(SavedAtlas::from_record)
        .transpose()?;
    let mut plan = prior
        .as_ref()
        .map(SavedAtlas::generation)
        .unwrap_or_default();
    if let Some(options) = raw {
        let fields = options
            .as_object()
            .ok_or_else(|| StoreError::Payload("atlas_generation must be an object".into()))?;
        plan = plan.with_options(fields).map_err(StoreError::Payload)?;
    }
    let custom = plan.factions.is_some()
        || plan
            .regions
            .iter()
            .any(|region| region.faction_id.is_some())
        || prior.as_ref().is_some_and(|s| s.custom_factions);
    if plan.factions.is_none() {
        plan.factions = Some(match &prior {
            Some(saved) if saved.custom_factions => saved.map.factions.clone(),
            _ => setting_factions(payload),
        });
    }
    let illustrate = plan.illustrate;
    let mut saved = if let Some(mut saved) = prior {
        let map = saved.map.reconfigured(&plan).map_err(StoreError::Payload)?;
        if !saved.map.same_cartography(&map) {
            saved.art.clear();
        }
        saved.map = map;
        saved
    } else {
        let seed = plan.seed.unwrap_or_else(|| map_seed(id));
        SavedAtlas {
            map: plan
                .build(seed, atlas_locale(payload), None)
                .map_err(StoreError::Payload)?,
            art: String::new(),
            upload_revision: String::new(),
            illustrate,
            custom_factions: custom,
            campaign_art: BTreeMap::new(),
        }
    };
    saved.illustrate = illustrate;
    saved.custom_factions = custom;
    if raw.is_some() {
        payload["atlas_generation"] = serde_json::json!(saved.generation());
    }
    Ok(serde_json::json!(saved))
}

impl SavedAtlas {
    pub fn generation(&self) -> AtlasGeneration {
        AtlasGeneration {
            settings: self.map.settings,
            seed: Some(self.map.seed),
            biomes: self.map.biomes.clone(),
            illustrate: self.illustrate,
            factions: self.custom_factions.then(|| self.map.factions.clone()),
            regions: self.map.regions.clone(),
        }
    }
    pub fn revision(&self) -> String {
        self.map.revision()
    }

    pub fn from_record(value: Value) -> Result<Self, StoreError> {
        let terrain_only_art = value["map"].get("factions").is_none();
        let mut saved: Self = serde_json::from_value(value)
            .map_err(|error| StoreError::Payload(format!("invalid world atlas: {error}")))?;
        if (!saved.art.is_empty() && !is_atlas_art(&saved.art))
            || (!saved.upload_revision.is_empty()
                && (saved.upload_revision.len() != 16
                    || !saved
                        .upload_revision
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))))
            || saved.campaign_art.iter().any(|(key, name)| {
                key.len() != 64
                    || !key
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                    || (!name.is_empty() && !is_atlas_art(name))
            })
        {
            return Err(StoreError::Payload("invalid atlas image filename".into()));
        }
        if terrain_only_art {
            saved.art.clear();
            saved.campaign_art.clear();
        }
        Ok(saved)
    }
}

pub(super) fn is_atlas_art(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    matches!(ext, "png" | "webp" | "jpg")
        && stem.strip_prefix("atlas-").is_some_and(|id| {
            id.len() == 16
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

impl WorldStore {
    fn atlas_envelope(&self, id: &str) -> Result<WorldEnvelope, StoreError> {
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(StoreError::Payload("invalid world id".into()));
        }
        self.read_envelope(id)?
            .ok_or_else(|| StoreError::WorldNotFound(id.into()))
    }

    fn envelope_with_atlas(&self, id: &str) -> Result<WorldEnvelope, StoreError> {
        let mut env = self.atlas_envelope(id)?;
        if env.atlas["map"].get("factions").is_none() {
            let old_art = env.atlas["art"]
                .as_str()
                .filter(|n| is_atlas_art(n))
                .map(str::to_owned);
            let new_map = env.atlas.is_null();
            env.atlas = configured_record(id, &mut env.payload, Some(env.atlas), new_map)?;
            self.write_envelope(&env)?;
            if let Some(old) = old_art {
                self.remove_unreferenced_atlas_art(&env, &old);
            }
        }
        Ok(env)
    }

    pub fn world_atlas(&self, id: &str) -> Result<SavedAtlas, StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        SavedAtlas::from_record(self.envelope_with_atlas(id)?.atlas)
    }

    pub fn atlas_art_source(&self, id: &str) -> Result<(SavedAtlas, Value), StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let env = self.envelope_with_atlas(id)?;
        let world = env.to_world_response();
        Ok((SavedAtlas::from_record(env.atlas)?, world))
    }

    pub fn launch_content(&self, id: &str) -> Result<(Value, u64, WorldAtlas), StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let mut env = self.envelope_with_atlas(id)?;
        let mut saved = SavedAtlas::from_record(env.atlas.clone())?;
        let key = saved.map.cartography_key();
        self.register_campaign_art(&mut env, &mut saved, key)?;
        Ok((env.to_world_response(), env.version, saved.map))
    }

    fn register_campaign_art(
        &self,
        env: &mut WorldEnvelope,
        saved: &mut SavedAtlas,
        key: String,
    ) -> Result<(), StoreError> {
        if let Entry::Vacant(entry) = saved.campaign_art.entry(key) {
            entry.insert(saved.art.clone());
            env.atlas["campaign_art"] = serde_json::json!(&saved.campaign_art);
            self.write_envelope(env)?;
        }
        Ok(())
    }

    pub fn campaign_atlas_art(
        &self,
        id: &str,
        map: &WorldAtlas,
    ) -> Result<Option<String>, StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let mut env = self.envelope_with_atlas(id)?;
        let mut saved = SavedAtlas::from_record(env.atlas.clone())?;
        let key = map.cartography_key();
        if let Some(name) = saved.campaign_art.get(&key).filter(|name| !name.is_empty()) {
            return Ok(Some(name.clone()));
        }
        if !saved.map.same_landscape(map) {
            return Ok(None);
        }
        let source_key = saved.map.cartography_key();
        self.register_campaign_art(&mut env, &mut saved, source_key)?;
        Ok((!saved.art.is_empty()).then_some(saved.art))
    }

    pub fn generate_architect_atlas(
        &self,
        id: &str,
        mut plan: AtlasGeneration,
        expected: &str,
        starter: bool,
    ) -> Result<SavedAtlas, StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let mut env = self.envelope_with_atlas(id)?;
        let mut saved = SavedAtlas::from_record(env.atlas.clone())?;
        if saved.revision() != expected {
            return Err(StoreError::AtlasChanged);
        }
        let seed = match plan.seed {
            Some(seed) => seed,
            None => {
                let mut raw = [0; 4];
                getrandom::getrandom(&mut raw).map_err(|e| StoreError::Other(e.to_string()))?;
                u32::from_le_bytes(raw)
            }
        };
        let starter = starter && saved.campaign_art.is_empty();
        if !starter && plan.settings.site_density != saved.map.settings.site_density {
            return Err(StoreError::Payload("Site density applies only to initial creation. An established map keeps its places.".into()));
        }
        saved.custom_factions |=
            plan.factions.is_some() || plan.regions.iter().any(|r| r.faction_id.is_some());
        if plan.factions.is_none() {
            plan.factions = Some(saved.map.factions.clone());
        }
        saved.illustrate = plan.illustrate;
        let map = if !starter
            && seed == saved.map.seed
            && plan.settings == saved.map.settings
            && gml_world::atlas::AtlasRegion::same_layout(&saved.map.regions, &plan.regions)
        {
            saved.map.reconfigured(&plan)
        } else {
            plan.build(
                seed,
                atlas_locale(&env.payload),
                (!starter).then_some(&saved.map),
            )
        }
        .map_err(StoreError::Payload)?;
        if !saved.map.same_cartography(&map) {
            saved.art.clear();
        }
        saved.map = map;
        env.payload["atlas_generation"] = serde_json::json!(saved.generation());
        self.write_changed_atlas(env, saved)
    }

    pub fn edit_atlas(
        &self,
        id: &str,
        base_revision: &str,
        edits: AtlasEdits,
    ) -> Result<Option<SavedAtlas>, StoreError> {
        Ok(self
            .edit_atlas_with_versions(id, base_revision, edits)?
            .map(|(saved, _, _)| saved))
    }

    pub fn edit_atlas_with_versions(
        &self,
        id: &str,
        base_revision: &str,
        edits: AtlasEdits,
    ) -> Result<Option<(SavedAtlas, u64, u64)>, StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let env = self.envelope_with_atlas(id)?;
        let version = env.version;
        let mut saved = SavedAtlas::from_record(env.atlas.clone())?;
        if saved.revision() != base_revision {
            return Ok(None);
        }
        let map = saved.map.edited(edits).map_err(StoreError::Payload)?;
        if map == saved.map {
            return Ok(Some((saved, version, version)));
        }
        if !saved.map.same_cartography(&map) && !map.only_added_adventure_sites(&saved.map) {
            saved.art.clear();
        }
        saved.map = map;
        let saved = self.write_changed_atlas(env, saved)?;
        Ok(Some((saved, version, version.saturating_add(1))))
    }

    fn write_changed_atlas(
        &self,
        mut env: WorldEnvelope,
        saved: SavedAtlas,
    ) -> Result<SavedAtlas, StoreError> {
        let old_art = env.atlas["art"]
            .as_str()
            .filter(|name| *name != saved.art && is_atlas_art(name))
            .map(str::to_owned);
        env.atlas = serde_json::to_value(&saved).map_err(|e| StoreError::Payload(e.to_string()))?;
        env.version = env.version.saturating_add(1);
        env.updated_at = now_timestamp()?;
        self.write_envelope(&env)?;
        if let Some(name) = old_art {
            self.remove_unreferenced_atlas_art(&env, &name);
        }
        Ok(saved)
    }

    pub(super) fn remove_unreferenced_atlas_art(&self, env: &WorldEnvelope, filename: &str) {
        let archived = env.atlas["campaign_art"]
            .as_object()
            .is_some_and(|history| history.values().any(|name| name == filename));
        if is_atlas_art(filename) && env.atlas["art"] != filename && !archived {
            let _ = std::fs::remove_file(self.asset_path(&env.id, filename));
        }
    }

    pub fn save_atlas_art(
        &self,
        id: &str,
        expected: &WorldAtlas,
        extension: &str,
        bytes: &[u8],
    ) -> Result<Option<SavedAtlas>, StoreError> {
        self.store_atlas_art(
            id,
            ArtTarget::Cartography {
                map: expected,
                upload_revision: None,
            },
            extension,
            bytes,
        )
    }

    pub fn save_generated_atlas_art(
        &self,
        id: &str,
        source: &SavedAtlas,
        extension: &str,
        bytes: &[u8],
    ) -> Result<Option<SavedAtlas>, StoreError> {
        self.store_atlas_art(
            id,
            ArtTarget::Cartography {
                map: &source.map,
                upload_revision: Some(&source.upload_revision),
            },
            extension,
            bytes,
        )
    }

    pub fn save_uploaded_atlas_art(
        &self,
        id: &str,
        base_revision: &str,
        extension: &str,
        bytes: &[u8],
    ) -> Result<Option<SavedAtlas>, StoreError> {
        self.store_atlas_art(id, ArtTarget::Revision(base_revision), extension, bytes)
    }

    fn store_atlas_art(
        &self,
        id: &str,
        target: ArtTarget<'_>,
        extension: &str,
        bytes: &[u8],
    ) -> Result<Option<SavedAtlas>, StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let mut env = self.envelope_with_atlas(id)?;
        let mut saved = SavedAtlas::from_record(env.atlas.take())?;
        let (current, key) = match target {
            ArtTarget::Revision(revision) => {
                if saved.revision() != revision {
                    return Ok(None);
                }
                saved.upload_revision = token_urlsafe(12);
                (true, saved.map.cartography_key())
            }
            ArtTarget::Cartography {
                map,
                upload_revision,
            } => {
                let current = saved.map.same_cartography(map);
                let key = map.cartography_key();
                if current
                    && upload_revision.is_some_and(|expected| saved.upload_revision != expected)
                    || !current && !saved.campaign_art.get(&key).is_some_and(String::is_empty)
                {
                    return Ok(None);
                }
                (current, key)
            }
        };
        let name = format!("atlas-{}.{extension}", token_urlsafe(12));
        if !is_atlas_art(&name) {
            return Err(StoreError::Payload("unsupported atlas image".into()));
        }
        self.write_asset(id, &name, bytes)?;
        let old_art = current.then(|| std::mem::replace(&mut saved.art, name.clone()));
        if let Some(archived) = saved.campaign_art.get_mut(&key) {
            archived.clone_from(&name);
        }
        env.atlas = serde_json::to_value(&saved).map_err(|e| StoreError::Payload(e.to_string()))?;
        if let Err(error) = self.write_envelope(&env) {
            let _ = std::fs::remove_file(self.asset_path(id, &name));
            return Err(error);
        }
        if let Some(old) = old_art {
            self.remove_unreferenced_atlas_art(&env, &old);
        }
        Ok(current.then_some(saved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_world::atlas::{AtlasTile, Biome};

    fn relayout(store: &WorldStore, id: &str, seed: u32) -> SavedAtlas {
        let current = store.world_atlas(id).unwrap();
        let mut plan = current.generation();
        plan.seed = Some(seed);
        store
            .generate_architect_atlas(id, plan, &current.revision(), false)
            .unwrap()
    }

    #[test]
    fn new_ruins_and_dungeons_keep_existing_art_and_discoveries_can_diverge() {
        use gml_world::atlas::{AtlasSiteChange, SiteKind};
        let tmp = tempfile::tempdir().unwrap();
        let store = WorldStore::new(tmp.path()).unwrap();
        let row = store
            .create_world(serde_json::json!({"title":"Marshes"}))
            .unwrap();
        let id = row["id"].as_str().unwrap();
        let (_, _, original) = store.launch_content(id).unwrap();
        let art = store
            .save_atlas_art(id, &original, "png", b"chart")
            .unwrap()
            .unwrap()
            .art;
        for kind in [SiteKind::Dungeon, SiteKind::Ruin] {
            let map = store.world_atlas(id).unwrap().map;
            let (edits, _) = map
                .site_edits(
                    true,
                    AtlasSiteChange {
                        kind: Some(kind),
                        name: Some(format!("New {}", kind.as_str())),
                        reason: "Exploration".into(),
                        ..Default::default()
                    },
                )
                .unwrap();
            let next = store
                .edit_atlas(id, &map.revision(), edits)
                .unwrap()
                .unwrap();
            assert_eq!(next.art, art);
            assert_eq!(
                store.campaign_atlas_art(id, &original).unwrap().as_deref(),
                Some(art.as_str())
            );
            assert_eq!(
                store.campaign_atlas_art(id, &next.map).unwrap().as_deref(),
                Some(art.as_str())
            );
        }
        let other = WorldAtlas::generate(original.seed.wrapping_add(1), original.settings).unwrap();
        assert_eq!(store.campaign_atlas_art(id, &other).unwrap(), None);
    }

    #[test]
    fn failed_relayout_cannot_replace_the_catalog_or_invalidate_the_illustration() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorldStore::new(dir.path()).unwrap();
        let world = store
            .create_world(serde_json::json!({"title":"Shore"}))
            .unwrap();
        let id = world["id"].as_str().unwrap();
        let saved = store.world_atlas(id).unwrap();
        let with_art = store
            .save_atlas_art(id, &saved.map, "png", b"chart")
            .unwrap()
            .unwrap();
        let version = store.world_version(id).unwrap();
        let mut plan = saved.generation();
        plan.settings.width = 16;
        plan.settings.height = 12;
        plan.settings.land_percent = 20;
        assert!(matches!(
            store.generate_architect_atlas(id, plan, &saved.revision(), false),
            Err(StoreError::Payload(_))
        ));
        let mut sparse = saved.generation();
        sparse.settings.site_density = 1;
        assert!(matches!(
            store.generate_architect_atlas(id, sparse, &saved.revision(), false),
            Err(StoreError::Payload(_))
        ));
        let current = store.world_atlas(id).unwrap();
        assert_eq!(current.map, saved.map);
        assert_eq!(current.art, with_art.art);
        assert_eq!(store.world_version(id).unwrap(), version);
    }

    #[test]
    fn manual_atlas_uploads_reject_old_maps_and_supersede_only_older_image_requests() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorldStore::new(dir.path()).unwrap();
        let package = store
            .create_world(serde_json::json!({"title":"Salt Road"}))
            .unwrap();
        let id = package["id"].as_str().unwrap();
        let (old, world) = store.atlas_art_source(id).unwrap();
        assert_eq!(world["title"], "Salt Road");
        store.launch_content(id).unwrap();
        let current = relayout(&store, id, old.map.seed.wrapping_add(1));
        assert!(store
            .save_uploaded_atlas_art(id, &old.revision(), "png", b"stale upload")
            .unwrap()
            .is_none());
        assert!(store.campaign_atlas_art(id, &old.map).unwrap().is_none());
        let uploaded = store
            .save_uploaded_atlas_art(id, &current.revision(), "png", b"custom")
            .unwrap()
            .unwrap();
        assert!(store
            .save_generated_atlas_art(id, &current, "png", b"late rewrite")
            .unwrap()
            .is_none());
        assert_eq!(store.world_atlas(id).unwrap().art, uploaded.art);
        assert!(store.campaign_atlas_art(id, &old.map).unwrap().is_none());
        let reopened = WorldStore::new(dir.path()).unwrap();
        assert_eq!(
            reopened.world_atlas(id).unwrap().upload_revision,
            uploaded.upload_revision
        );
        let fresh = reopened
            .save_generated_atlas_art(id, &uploaded, "png", b"requested redraw")
            .unwrap()
            .unwrap();
        assert_ne!(fresh.art, uploaded.art);
        assert!(reopened
            .save_generated_atlas_art(id, &current, "png", b"older job")
            .unwrap()
            .is_none());
        let latest = reopened
            .save_generated_atlas_art(id, &uploaded, "png", b"new art direction")
            .unwrap()
            .unwrap();
        assert_ne!(latest.art, fresh.art);
    }

    #[test]
    fn a_late_illustration_can_complete_a_launched_campaign_after_its_package_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorldStore::new(dir.path()).unwrap();
        let package = store
            .create_world(serde_json::json!({"title":"Salt Road"}))
            .unwrap();
        let id = package["id"].as_str().unwrap();
        let (_, version, original) = store.launch_content(id).unwrap();
        assert_eq!(store.world_version(id).unwrap(), version);
        assert!(store.campaign_atlas_art(id, &original).unwrap().is_none());
        let scaled = store
            .update_world(
                id,
                serde_json::json!({"atlas_generation": {"settings":{"km_per_hex":70}}}),
            )
            .unwrap();
        assert_eq!(scaled["atlas_generation"]["settings"]["km_per_hex"], 70);
        let new_map = relayout(&store, id, original.seed.wrapping_add(1));
        assert!(!new_map.map.same_cartography(&original));
        assert!(store
            .save_atlas_art(id, &original, "png", b"first")
            .unwrap()
            .is_none());
        assert!(store.world_atlas(id).unwrap().art.is_empty());
        let name = store.campaign_atlas_art(id, &original).unwrap().unwrap();
        assert_eq!(store.read_asset(id, &name).unwrap().unwrap(), b"first");
        assert!(store
            .save_atlas_art(id, &original, "png", b"duplicate")
            .unwrap()
            .is_none());
        assert_eq!(
            store.campaign_atlas_art(id, &original).unwrap(),
            Some(name.clone())
        );
        store
            .save_atlas_art(id, &new_map.map, "png", b"second")
            .unwrap()
            .unwrap();
        assert_eq!(
            WorldStore::new(dir.path())
                .unwrap()
                .campaign_atlas_art(id, &original)
                .unwrap(),
            Some(name)
        );
        let mut malformed = store.read_envelope(id).unwrap().unwrap().atlas;
        malformed["campaign_art"][original.cartography_key()] = serde_json::json!("../world.json");
        assert!(SavedAtlas::from_record(malformed).is_err());
    }

    #[test]
    fn older_packages_restore_roads_and_lore_without_reusing_terrain_only_illustrations() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorldStore::new(dir.path()).unwrap();
        let package = store
            .create_world(serde_json::json!({
                "title":"Salt marsh", "world_lore":{"power_centers":["Salt Council"]},
                "atlas_generation":{"seed":42}
            }))
            .unwrap();
        let id = package["id"].as_str().unwrap();
        let expected = store.world_atlas(id).unwrap().map;
        let old_art = store
            .save_atlas_art(id, &expected, "png", b"legacy terrain")
            .unwrap()
            .unwrap()
            .art;
        let mut env = store.read_envelope(id).unwrap().unwrap();
        let map = &mut env.atlas["map"];
        map.as_object_mut().unwrap().remove("factions");
        for key in ["roads", "bridges"] {
            map["geography"].as_object_mut().unwrap().remove(key);
        }
        for site in map["sites"].as_array_mut().unwrap() {
            site.as_object_mut().unwrap().remove("faction_id");
        }
        store.write_envelope(&env).unwrap();
        let restored = store.world_atlas(id).unwrap();
        assert_eq!(restored.map, expected);
        assert!(restored.art.is_empty() && !store.has_asset(id, &old_art));
        assert_eq!(store.launch_content(id).unwrap().2, expected);
    }

    #[test]
    fn authored_factions_override_lore_across_settings_edits_and_regeneration() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorldStore::new(dir.path()).unwrap();
        let package = store.create_world(serde_json::json!({
            "title":"Sapphire", "world_lore":{"genre":"science fiction","cultures":["Reef builders","Survey crews"]},
            "atlas_generation":{"seed":42}
        })).unwrap();
        let id = package["id"].as_str().unwrap();
        let automatic = store.world_atlas(id).unwrap();
        assert!(!automatic.custom_factions);
        assert_eq!(automatic.map.factions[0].culture, "Reef builders");
        store
            .update_world(
                id,
                serde_json::json!({"atlas_generation":{"seed":42,"settings":{"km_per_hex":30}}}),
            )
            .unwrap();
        let scaled = store.world_atlas(id).unwrap();
        assert_eq!(scaled.map.sites, automatic.map.sites);
        assert!(!scaled.custom_factions);
        store
            .update_world(
                id,
                serde_json::json!({"world_lore":{"cultures":["Floating cities"]}}),
            )
            .unwrap();
        assert_eq!(
            store.world_atlas(id).unwrap().map.factions[0].name,
            "Floating cities"
        );
        let custom = serde_json::json!([{"id":"spire", "name":"Spire Council", "culture":"Islanders", "architecture":"Salt-glass towers"}]);
        store
            .update_world(
                id,
                serde_json::json!({"atlas_generation":{"seed":42,"factions":custom}}),
            )
            .unwrap();
        store
            .update_world(
                id,
                serde_json::json!({"world_lore":{"power_centers":["New Order"]}}),
            )
            .unwrap();
        let next = relayout(&store, id, 74);
        assert!(next.custom_factions);
        assert_eq!(serde_json::json!(next.map.factions), custom);
        assert_eq!(next.map.sites[0].faction_id.as_deref(), Some("spire"));
    }

    #[test]
    fn atlas_edits_are_atomic_versioned_and_keep_only_matching_cartography() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorldStore::new(dir.path()).unwrap();
        let package = store
            .create_world(serde_json::json!({"title":"Waystone"}))
            .unwrap();
        let id = package["id"].as_str().unwrap();
        let original = store.world_atlas(id).unwrap();
        let base = original.revision();
        let art = store
            .save_atlas_art(id, &original.map, "png", b"picture")
            .unwrap()
            .unwrap()
            .art;
        let version = store.world_version(id).unwrap();
        let existing = original.map.sites[0].clone();
        let unchanged = AtlasEdits {
            sites: vec![existing.clone()],
            ..Default::default()
        };
        assert_eq!(
            store.edit_atlas(id, &base, unchanged).unwrap().unwrap().art,
            art
        );
        assert_eq!(store.world_version(id).unwrap(), version);

        let mut renamed = existing.clone();
        renamed.name = "Changed name".into();
        let edits = AtlasEdits {
            sites: vec![renamed.clone()],
            ..Default::default()
        };
        let saved = store.edit_atlas(id, &base, edits.clone()).unwrap().unwrap();
        assert!(saved.art.is_empty());
        assert!(!store.has_asset(id, &art));
        assert!(store.edit_atlas(id, &base, edits).unwrap().is_none());
        assert!(matches!(
            store.generate_architect_atlas(id, saved.generation(), &base, false),
            Err(StoreError::AtlasChanged)
        ));
        assert_eq!(store.world_version(id).unwrap(), version + 1);
        assert!(store
            .save_atlas_art(id, &original.map, "png", b"stale picture")
            .unwrap()
            .is_none());
        let rerender = store
            .save_atlas_art(id, &saved.map, "png", b"new picture")
            .unwrap()
            .unwrap();
        assert_eq!(rerender.revision(), saved.revision());
        assert_eq!(rerender.map.site(&renamed.place_id), Some(&renamed));
        let flooded = AtlasTile {
            x: existing.x,
            y: existing.y,
            biome: Biome::Ocean,
            biome_id: None,
            region_id: None,
        };
        let invalid = AtlasEdits {
            tiles: vec![flooded.clone()],
            ..Default::default()
        };
        assert!(matches!(
            store.edit_atlas(id, &saved.revision(), invalid),
            Err(StoreError::Payload(_))
        ));
        assert!(store.has_asset(id, &rerender.art));
        assert_eq!(store.world_version(id).unwrap(), version + 1);

        let edits = AtlasEdits {
            tiles: vec![flooded],
            removed_sites: vec![existing.place_id],
            ..Default::default()
        };
        let changed = store
            .edit_atlas(id, &saved.revision(), edits)
            .unwrap()
            .unwrap();
        assert!(changed.art.is_empty());
        assert!(!store.has_asset(id, &rerender.art));
        assert!(store
            .save_atlas_art(id, &saved.map, "png", b"stale picture")
            .unwrap()
            .is_none());
        let reopened = WorldStore::new(dir.path()).unwrap();
        assert_eq!(reopened.launch_content(id).unwrap().2, changed.map);
        assert_eq!(reopened.world_version(id).unwrap(), version + 2);
    }
}
