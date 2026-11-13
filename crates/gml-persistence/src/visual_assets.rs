//! Chat-scoped generated visuals.
//!
//! These references belong to a dialog rather than to reusable world/story
//! packages: generated files are stored by the application and the chat keeps
//! only their stable serving URLs plus provider metadata.

use std::collections::BTreeMap;

use gml_config::DEFAULT_IMAGE_STYLE;
use serde::{Deserialize, Serialize};

/// One generated image persisted by the application.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogVisualAsset {
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// Art style the picture was drawn in, so a later change of the style can be
    /// told from a picture that is still current.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub style: String,
    /// What a character picture shows (appearance, condition, marks), compared
    /// with the character's current look to see when it has gone out of date.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub look: String,
    /// Turn the picture was drawn on, so a character is not redrawn every turn.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turn: i64,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

impl DialogVisualAsset {
    /// Whether the picture was drawn in `style`. Pictures from before styles were
    /// recorded were drawn in the built-in default.
    pub fn drawn_in(&self, style: &str) -> bool {
        if self.style.is_empty() {
            style == DEFAULT_IMAGE_STYLE
        } else {
            self.style == style
        }
    }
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

/// Generated portraits and location art owned by one saved dialog.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DialogVisualAssets {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub characters: BTreeMap<String, DialogVisualAsset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub locations: BTreeMap<String, DialogVisualAsset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub location_meta: BTreeMap<String, LocationArtMeta>,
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
            && self.last_location.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn location_meta_round_trips_and_old_payloads_still_load() {
        let mut assets = DialogVisualAssets::default();
        assets.location_meta.insert(
            "tavern".to_string(),
            LocationArtMeta {
                variant: "night".to_string(),
                prompt: "a tavern".to_string(),
            },
        );
        assets.last_location = "tavern".to_string();

        let json = serde_json::to_value(&assets).unwrap();
        let back: DialogVisualAssets = serde_json::from_value(json).unwrap();
        assert_eq!(back, assets);

        let legacy: DialogVisualAssets = serde_json::from_value(serde_json::json!({
            "characters": {"npc": {"url": "/image-files/run/a.png"}},
            "sprites": {"npc": [{"id": "base", "url": "/image-files/run/b.png"}]},
            "stage": {"location_key": "hall", "actors": []},
        }))
        .unwrap();
        assert!(legacy.location_meta.is_empty());
        assert!(!legacy.is_empty());
    }
}
