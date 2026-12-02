use super::{now_timestamp, token_urlsafe, StoreError, WorldEnvelope, WorldStore};
use gml_world::atlas::{AtlasEdits, AtlasGeneration, AtlasSettings, WorldAtlas};
use gml_world::canon::ids::hash_parts;
use gml_world::World;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize)]
pub struct SavedAtlas {
    pub map: WorldAtlas,
    #[serde(default)]
    pub art: String,
    #[serde(default = "enabled")]
    pub illustrate: bool,
}

fn enabled() -> bool {
    true
}

fn default_map(identity: &str) -> Result<WorldAtlas, StoreError> {
    let seed = hash_parts(&["world_atlas", identity]) as u32;
    WorldAtlas::generate(seed, AtlasSettings::default()).map_err(StoreError::Payload)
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
    default_map(&identity)
}

fn record(map: WorldAtlas) -> Result<Value, StoreError> {
    serde_json::to_value(SavedAtlas {
        map,
        art: String::new(),
        illustrate: true,
    })
    .map_err(|error| StoreError::Payload(error.to_string()))
}

pub(super) fn initial_record(id: &str) -> Result<Value, StoreError> {
    record(default_map(id)?)
}

pub(super) fn configured_record(
    id: &str,
    payload: &mut Value,
    previous: Option<Value>,
) -> Result<Value, StoreError> {
    let Some(raw) = payload.get("atlas_generation") else {
        return match previous {
            Some(value) => Ok(value),
            None => initial_record(id),
        };
    };
    let plan: AtlasGeneration =
        serde_json::from_value(raw.clone()).map_err(|e| StoreError::Payload(e.to_string()))?;
    let mut saved = if let Some(value) = previous.filter(|v| !v.is_null()) {
        let mut saved = SavedAtlas::from_record(value)?;
        let map = saved.map.reconfigured(&plan).map_err(StoreError::Payload)?;
        if !saved.map.same_terrain(&map) {
            saved.art.clear();
        }
        saved.map = map;
        saved
    } else {
        let seed = plan
            .seed
            .unwrap_or_else(|| hash_parts(&["world_atlas", id]) as u32);
        SavedAtlas {
            map: WorldAtlas::generate_with_biomes(seed, plan.settings, plan.biomes.clone())
                .map_err(StoreError::Payload)?,
            art: String::new(),
            illustrate: plan.illustrate,
        }
    };
    saved.illustrate = plan.illustrate;
    payload["atlas_generation"] = serde_json::json!(saved.generation());
    Ok(serde_json::json!(saved))
}

impl SavedAtlas {
    pub fn generation(&self) -> AtlasGeneration {
        AtlasGeneration {
            settings: self.map.settings,
            seed: Some(self.map.seed),
            biomes: self.map.biomes.clone(),
            illustrate: self.illustrate,
        }
    }
    pub fn revision(&self) -> String {
        self.map.revision()
    }

    pub fn from_record(value: Value) -> Result<Self, StoreError> {
        let saved: Self = serde_json::from_value(value)
            .map_err(|error| StoreError::Payload(format!("invalid world atlas: {error}")))?;
        saved.map.validate().map_err(StoreError::Payload)?;
        if !saved.art.is_empty() && !is_atlas_art(&saved.art) {
            return Err(StoreError::Payload("invalid atlas image filename".into()));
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
        if env.atlas.is_null() {
            env.atlas = configured_record(id, &mut env.payload, None)?;
            self.write_envelope(&env)?;
        }
        Ok(env)
    }

    pub fn world_atlas(&self, id: &str) -> Result<SavedAtlas, StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        SavedAtlas::from_record(self.envelope_with_atlas(id)?.atlas)
    }

    pub fn launch_content(&self, id: &str) -> Result<(Value, u64, WorldAtlas), StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let env = self.envelope_with_atlas(id)?;
        Ok((
            env.to_world_response(),
            env.version,
            SavedAtlas::from_record(env.atlas)?.map,
        ))
    }

    pub fn regenerate_atlas(
        &self,
        id: &str,
        seed: u32,
        settings: AtlasSettings,
    ) -> Result<SavedAtlas, StoreError> {
        self.regenerate_atlas_if_current(id, seed, settings, None)?
            .ok_or_else(|| StoreError::Other("unexpected world atlas conflict".into()))
    }

    pub fn regenerate_atlas_if_current(
        &self,
        id: &str,
        seed: u32,
        settings: AtlasSettings,
        expected: Option<&str>,
    ) -> Result<Option<SavedAtlas>, StoreError> {
        let plan = AtlasGeneration {
            settings,
            seed: Some(seed),
            ..Default::default()
        };
        self.regenerate(id, &plan, expected, true)
    }

    pub fn generate_atlas(
        &self,
        id: &str,
        plan: &AtlasGeneration,
        expected: Option<&str>,
    ) -> Result<Option<SavedAtlas>, StoreError> {
        self.regenerate(id, plan, expected, false)
    }

    fn regenerate(
        &self,
        id: &str,
        plan: &AtlasGeneration,
        expected: Option<&str>,
        preserve_palette: bool,
    ) -> Result<Option<SavedAtlas>, StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let mut env = self.atlas_envelope(id)?;
        let mut plan = plan.clone();
        if let Some(revision) = expected {
            if env.atlas.is_null() {
                env.atlas = configured_record(id, &mut env.payload, None)?;
            }
            if SavedAtlas::from_record(env.atlas.clone())?.revision() != revision {
                return Ok(None);
            }
        }
        if preserve_palette {
            if let Ok(saved) = SavedAtlas::from_record(env.atlas.clone()) {
                plan.biomes = saved.map.biomes;
                plan.illustrate = saved.illustrate;
            }
        }
        let seed = match plan.seed {
            Some(seed) => seed,
            None => {
                let mut raw = [0; 4];
                getrandom::getrandom(&mut raw).map_err(|e| StoreError::Other(e.to_string()))?;
                u32::from_le_bytes(raw)
            }
        };
        let map = WorldAtlas::generate_with_biomes(seed, plan.settings, plan.biomes)
            .map_err(StoreError::Payload)?;
        let saved = SavedAtlas {
            map,
            art: String::new(),
            illustrate: plan.illustrate,
        };
        env.payload["atlas_generation"] = serde_json::json!(saved.generation());
        self.write_changed_atlas(env, saved).map(Some)
    }

    pub fn edit_atlas(
        &self,
        id: &str,
        base_revision: &str,
        edits: AtlasEdits,
    ) -> Result<Option<SavedAtlas>, StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let env = self.envelope_with_atlas(id)?;
        let mut saved = SavedAtlas::from_record(env.atlas.clone())?;
        if saved.revision() != base_revision {
            return Ok(None);
        }
        let map = saved.map.edited(edits).map_err(StoreError::Payload)?;
        if map == saved.map {
            return Ok(Some(saved));
        }
        if !saved.map.same_terrain(&map) {
            saved.art.clear();
        }
        saved.map = map;
        self.write_changed_atlas(env, saved).map(Some)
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
            let _ = std::fs::remove_file(self.asset_path(&env.id, &name));
        }
        Ok(saved)
    }

    pub fn save_atlas_art(
        &self,
        id: &str,
        expected: &WorldAtlas,
        extension: &str,
        bytes: &[u8],
    ) -> Result<Option<SavedAtlas>, StoreError> {
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let mut env = self.atlas_envelope(id)?;
        let mut saved = SavedAtlas::from_record(env.atlas.take())?;
        if !saved.map.same_terrain(expected) {
            return Ok(None);
        }
        let name = format!("atlas-{}.{extension}", token_urlsafe(12));
        if !is_atlas_art(&name) {
            return Err(StoreError::Payload("unsupported atlas image".into()));
        }
        self.write_asset(id, &name, bytes)?;
        let old_art = std::mem::replace(&mut saved.art, name.clone());
        env.atlas = serde_json::to_value(&saved).map_err(|e| StoreError::Payload(e.to_string()))?;
        if let Err(error) = self.write_envelope(&env) {
            let _ = std::fs::remove_file(self.asset_path(id, &name));
            return Err(error);
        }
        if !old_art.is_empty() {
            let _ = std::fs::remove_file(self.asset_path(id, &old_art));
        }
        Ok(Some(saved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_world::atlas::{AtlasTile, Biome};

    #[test]
    fn atlas_edits_are_atomic_versioned_and_keep_only_matching_terrain_art() {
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
        assert_eq!(saved.art, art);
        assert!(store.has_asset(id, &art));
        assert!(store.edit_atlas(id, &base, edits).unwrap().is_none());
        assert!(store
            .regenerate_atlas_if_current(id, 4, Default::default(), Some(&base))
            .unwrap()
            .is_none());
        assert_eq!(store.world_version(id).unwrap(), version + 1);
        let rerender = store
            .save_atlas_art(id, &original.map, "png", b"new picture")
            .unwrap()
            .unwrap();
        assert_eq!(rerender.revision(), saved.revision());
        assert_eq!(rerender.map.site(&renamed.place_id), Some(&renamed));
        let flooded = AtlasTile {
            x: existing.x,
            y: existing.y,
            biome: Biome::Ocean,
            biome_id: None,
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
