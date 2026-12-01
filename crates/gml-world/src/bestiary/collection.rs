use super::{valid_id, valid_text, CreatureTemplate};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const COLLECTION_FORMAT: &str = "taleshift.bestiary-collection.v1";
pub const DEFAULT_COLLECTION_ID: &str = "default";
pub const MAX_COLLECTION_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_COLLECTION_SIZE: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BestiaryCollection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub style_override: String,
}

impl BestiaryCollection {
    pub fn validate(&self) -> Result<(), String> {
        if !valid_id(&self.id) {
            return Err("invalid bestiary collection id".into());
        }
        if !valid_text(&self.name, 160) || self.name.chars().any(char::is_control) {
            return Err("expected a collection name of 1–160 characters".into());
        }
        if !self.description.is_empty() && !valid_text(&self.description, 4000) {
            return Err("invalid bestiary collection description".into());
        }
        if self.style_override.chars().count() > 240
            || self.style_override.chars().any(char::is_control)
        {
            return Err("expected a single-line image style of at most 240 characters".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionPack {
    pub format: String,
    pub collection: BestiaryCollection,
    pub creatures: Vec<CreatureTemplate>,
}

pub fn validate_collection_cards(creatures: &[CreatureTemplate]) -> Result<(), String> {
    if creatures.len() > MAX_COLLECTION_SIZE {
        return Err(format!(
            "a bestiary collection archive allows up to {MAX_COLLECTION_SIZE} creatures"
        ));
    }
    let mut ids = BTreeSet::new();
    let mut bytes = 0;
    for creature in creatures {
        creature.validate()?;
        if !ids.insert(&creature.id) {
            return Err(format!("duplicate bestiary id: {}", creature.id));
        }
        bytes += serde_json::to_vec(creature)
            .map_err(|e| e.to_string())?
            .len();
        if bytes > MAX_COLLECTION_BYTES {
            return Err("bestiary collection archive exceeds 128 MiB".into());
        }
    }
    Ok(())
}

impl CollectionPack {
    pub fn validate(&self) -> Result<(), String> {
        if self.format != COLLECTION_FORMAT {
            return Err("unsupported bestiary collection format".into());
        }
        self.collection.validate()?;
        validate_collection_cards(&self.creatures)
    }
}
