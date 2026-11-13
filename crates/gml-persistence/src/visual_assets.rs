//! Chat-scoped generated visuals.
//!
//! These references belong to a dialog rather than to reusable world/story
//! packages: generated files are stored by the application and the chat keeps
//! only their stable serving URLs plus provider metadata.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Most outfits one character can hold. Older generated files stay on disk, so
/// the cap only bounds what the stage director has to choose from.
pub const MAX_SPRITES_PER_CHARACTER: usize = 6;

/// One generated image persisted by the application.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogVisualAsset {
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
}

/// How a location background was painted, kept beside its asset so a later
/// visit can tell whether the art still matches the time of day.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocationArtMeta {
    /// Time-of-day phase the art was painted for (`dawn`, `day`, `dusk`, `night`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub variant: String,
    /// Final text-to-image prompt, reused as-is by a plain regeneration.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
}

/// A full-body, background-free picture of one character in one outfit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogSprite {
    /// Stable per-character slug (`base`, `travel-cloak`, ...).
    pub id: String,
    /// Short human label shown to the player and the stage director.
    #[serde(default)]
    pub label: String,
    /// Outfit and state this sprite was drawn for.
    #[serde(default)]
    pub description: String,
    /// Transparent PNG, trimmed to the figure so the bottom edge is the feet.
    pub url: String,
    /// The picture the cutout was made from (figure on a plain background). It
    /// is what later outfits are drawn from, so identity carries over.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_url: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// `model` when a segmentation model produced the alpha channel,
    /// `fallback` for the flat-background heuristic.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cutout: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
}

/// Where one character stands on the stage. Coordinates are fractions of the
/// background: `x` is the horizontal centre, `y` the line the feet touch and
/// `scale` the sprite height.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StageActor {
    /// Character id, or the player visual id for the hero.
    pub id: String,
    #[serde(default)]
    pub sprite: String,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    #[serde(default)]
    pub flip: bool,
}

/// The latest arrangement of characters over the location background.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DialogStage {
    #[serde(default)]
    pub location_key: String,
    #[serde(default)]
    pub turn: i64,
    #[serde(default)]
    pub actors: Vec<StageActor>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Generated portraits, location art and sprites owned by one saved dialog.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DialogVisualAssets {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub characters: BTreeMap<String, DialogVisualAsset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub locations: BTreeMap<String, DialogVisualAsset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub location_meta: BTreeMap<String, LocationArtMeta>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sprites: BTreeMap<String, Vec<DialogSprite>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<DialogStage>,
    /// Key of the location whose art was last considered, so arriving somewhere
    /// else (or coming back at another hour) can be told from staying put.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_location: String,
}

impl DialogVisualAssets {
    pub fn is_empty(&self) -> bool {
        self.characters.is_empty()
            && self.locations.is_empty()
            && self.location_meta.is_empty()
            && self.sprites.is_empty()
            && self.stage.is_none()
            && self.last_location.is_empty()
    }

    pub fn sprites_of(&self, character_id: &str) -> &[DialogSprite] {
        self.sprites
            .get(character_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn sprite(&self, character_id: &str, sprite_id: &str) -> Option<&DialogSprite> {
        self.sprites_of(character_id)
            .iter()
            .find(|sprite| sprite.id == sprite_id)
    }

    /// Insert a sprite, replacing one with the same id in place. A character at
    /// the cap drops its oldest non-base outfit to make room.
    pub fn upsert_sprite(&mut self, character_id: &str, sprite: DialogSprite) {
        let list = self.sprites.entry(character_id.to_string()).or_default();
        if let Some(existing) = list.iter_mut().find(|item| item.id == sprite.id) {
            *existing = sprite;
            return;
        }
        if list.len() >= MAX_SPRITES_PER_CHARACTER {
            if let Some(index) = list.iter().position(|item| item.id != "base") {
                list.remove(index);
            }
        }
        list.push(sprite);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite(id: &str) -> DialogSprite {
        DialogSprite {
            id: id.to_string(),
            url: format!("/image-files/run/{id}.png"),
            ..DialogSprite::default()
        }
    }

    #[test]
    fn empty_assets_stay_out_of_the_payload() {
        let assets = DialogVisualAssets::default();
        assert!(assets.is_empty());
        assert_eq!(
            serde_json::to_value(&assets).unwrap(),
            serde_json::json!({})
        );
    }

    #[test]
    fn upsert_replaces_in_place_and_caps_outfits_keeping_the_base() {
        let mut assets = DialogVisualAssets::default();
        assets.upsert_sprite("mira", sprite("base"));
        for index in 0..MAX_SPRITES_PER_CHARACTER + 2 {
            assets.upsert_sprite("mira", sprite(&format!("outfit-{index}")));
        }
        let ids: Vec<_> = assets
            .sprites_of("mira")
            .iter()
            .map(|item| item.id.as_str())
            .collect();
        assert_eq!(ids.len(), MAX_SPRITES_PER_CHARACTER);
        assert_eq!(ids[0], "base");
        assert!(ids.contains(&"outfit-7"));
        assert!(!ids.contains(&"outfit-0"));

        let mut replacement = sprite("base");
        replacement.label = "Plain".to_string();
        assets.upsert_sprite("mira", replacement);
        assert_eq!(assets.sprite("mira", "base").unwrap().label, "Plain");
        assert_eq!(assets.sprites_of("mira").len(), MAX_SPRITES_PER_CHARACTER);
    }

    #[test]
    fn stage_and_sprites_round_trip_and_old_payloads_still_load() {
        let mut assets = DialogVisualAssets::default();
        assets.upsert_sprite("mira", sprite("base"));
        assets.location_meta.insert(
            "tavern".to_string(),
            LocationArtMeta {
                variant: "night".to_string(),
                prompt: "a tavern".to_string(),
            },
        );
        assets.stage = Some(DialogStage {
            location_key: "tavern".to_string(),
            turn: 4,
            actors: vec![StageActor {
                id: "mira".to_string(),
                sprite: "base".to_string(),
                x: 0.35,
                y: 0.9,
                scale: 0.6,
                flip: true,
            }],
            note: String::new(),
        });
        assets.last_location = "tavern".to_string();

        let json = serde_json::to_value(&assets).unwrap();
        let back: DialogVisualAssets = serde_json::from_value(json).unwrap();
        assert_eq!(back, assets);

        let legacy: DialogVisualAssets = serde_json::from_value(serde_json::json!({
            "characters": {"npc": {"url": "/image-files/run/a.png"}},
        }))
        .unwrap();
        assert!(legacy.stage.is_none());
        assert!(legacy.sprites.is_empty());
        assert!(!legacy.is_empty());
    }
}
