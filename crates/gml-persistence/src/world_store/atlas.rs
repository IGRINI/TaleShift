use super::{now_timestamp, token_urlsafe, StoreError, WorldEnvelope, WorldStore};
use gml_world::atlas::{AtlasSettings, WorldAtlas};
use gml_world::canon::ids::hash_parts;
use gml_world::World;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize)]
pub struct SavedAtlas {
    pub map: WorldAtlas,
    #[serde(default)]
    pub art: String,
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
    })
    .map_err(|error| StoreError::Payload(error.to_string()))
}

pub(super) fn initial_record(id: &str) -> Result<Value, StoreError> {
    record(default_map(id)?)
}

impl SavedAtlas {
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

fn is_atlas_art(name: &str) -> bool {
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
            env.atlas = initial_record(id)?;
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
        let map = WorldAtlas::generate(seed, settings).map_err(StoreError::Payload)?;
        let _guard = self.write_lock.lock().expect("world write lock poisoned");
        let mut env = self.atlas_envelope(id)?;
        let old_art = env.atlas["art"]
            .as_str()
            .filter(|name| is_atlas_art(name))
            .map(str::to_owned);
        env.atlas = record(map)?;
        env.version = env.version.saturating_add(1);
        env.updated_at = now_timestamp()?;
        self.write_envelope(&env)?;
        if let Some(name) = old_art {
            let _ = std::fs::remove_file(self.asset_path(id, &name));
        }
        SavedAtlas::from_record(env.atlas)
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
        if saved.map != *expected {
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
