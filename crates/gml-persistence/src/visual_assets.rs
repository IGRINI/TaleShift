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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait_location: Option<String>,
    /// Turn the picture was drawn on, so a character is not redrawn every turn.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turn: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub neutral_base: bool,
    /// Every picture this one replaced, oldest first. The files are never deleted,
    /// so the very first portrait can always be found again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous: Vec<String>,
}

/// Replaced pictures remembered per character (the first one is always kept).
const MAX_PREVIOUS: usize = 30;

fn is_zero(value: &i64) -> bool {
    *value == 0
}

impl DialogVisualAsset {
    /// The picture that identifies the character to an image model.
    pub fn identity_url(&self) -> &str {
        if self.base.is_empty() {
            &self.url
        } else {
            &self.base
        }
    }

    pub fn has_neutral_base(&self) -> bool {
        self.neutral_base && !self.base.is_empty()
    }

    pub fn has_scene_portrait(&self) -> bool {
        self.has_neutral_base() && self.url != self.base
    }

    pub fn replacing(mut self, old: Option<&DialogVisualAsset>) -> Self {
        match old {
            Some(old) => {
                self.previous = old.previous.clone();
                if old.url != self.url && !self.previous.contains(&old.url) {
                    self.previous.push(old.url.clone());
                }
                while self.previous.len() > MAX_PREVIOUS {
                    self.previous.remove(1);
                }
                self.base = if old.has_neutral_base() {
                    old.base.clone()
                } else {
                    self.url.clone()
                };
            }
            None => self.base = self.url.clone(),
        }
        self.neutral_base = true;
        self
    }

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneMoment {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    pub location: String,
    pub scene_id: String,
    pub background: String,
    pub cast: Vec<String>,
    pub image: DialogVisualAsset,
}

/// Generated portraits and location art owned by one saved dialog.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DialogVisualAssets {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub characters: BTreeMap<String, DialogVisualAsset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub locations: BTreeMap<String, DialogVisualAsset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_moment: Option<SceneMoment>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub location_meta: BTreeMap<String, LocationArtMeta>,
    /// Key of the location whose art was last considered, so arriving somewhere
    /// else (or coming back at another hour) can be told from staying put.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_location: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pending: BTreeMap<String, serde_json::Value>,
}

impl DialogVisualAssets {
    pub fn is_empty(&self) -> bool {
        self.characters.is_empty()
            && self.locations.is_empty()
            && self.scene_moment.is_none()
            && self.location_meta.is_empty()
            && self.last_location.is_empty()
            && self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(url: &str) -> DialogVisualAsset {
        DialogVisualAsset {
            url: url.to_string(),
            ..DialogVisualAsset::default()
        }
    }

    #[test]
    fn replaced_portraits_are_remembered_and_edits_keep_the_base() {
        let first = shot("/a.png").replacing(None);
        assert_eq!(first.identity_url(), "/a.png");

        let edit = shot("/b.png").replacing(Some(&first));
        assert_eq!(edit.previous, vec!["/a.png"]);
        assert_eq!(
            edit.identity_url(),
            "/a.png",
            "an edit does not move the base"
        );

        let fresh = shot("/c.png").replacing(Some(&edit));
        assert_eq!(fresh.previous, vec!["/a.png", "/b.png"]);
        assert_eq!(
            fresh.identity_url(),
            "/a.png",
            "a new scene drawing keeps the original neutral reference"
        );

        let mut latest = fresh;
        for index in 0..40 {
            latest = shot(&format!("/n{index}.png")).replacing(Some(&latest));
        }
        assert_eq!(
            latest.previous[0], "/a.png",
            "the first portrait is never forgotten"
        );
        assert!(latest.previous.len() <= 30);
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
