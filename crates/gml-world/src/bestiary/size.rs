use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CreatureSize {
    Tiny,
    Small,
    #[default]
    Medium,
    Large,
    Huge,
    Gargantuan,
}

impl CreatureSize {
    pub const ALL: [Self; 6] = [
        Self::Tiny,
        Self::Small,
        Self::Medium,
        Self::Large,
        Self::Huge,
        Self::Gargantuan,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tiny => "tiny",
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Huge => "huge",
            Self::Gargantuan => "gargantuan",
        }
    }

    pub fn image_scale_hint(self) -> &'static str {
        match self {
            Self::Tiny => "tiny, small enough to perch on a hand or forearm. Show a close view beside a familiar small feature already in the scene, such as a single leaf, blossom, or door handle, at the same depth",
            Self::Small => {
                "small, much smaller than an adult human, about the scale of a child or a small dog"
            }
            Self::Medium => "medium, roughly the overall size of an adult human",
            Self::Large => {
                "large, substantially larger than an adult human, about the scale of a horse"
            }
            Self::Huge => "huge, several adult human lengths in scale, comparable to an elephant",
            Self::Gargantuan => {
                "gargantuan, building-sized or larger. Use a wide establishing view that shows the whole creature next to a complete recognizable feature of its setting at the same depth. In a settlement its body spans several roofs or doorways and rises above the roofline. In wilderness or space use comparable terrain or structures already present"
            }
        }
    }

    pub(super) fn legacy_default(id: &str) -> Self {
        #[derive(Deserialize)]
        struct Entry {
            id: String,
            size: CreatureSize,
        }
        #[derive(Deserialize)]
        struct Seeds {
            creatures: Vec<Entry>,
        }
        static SIZES: LazyLock<BTreeMap<String, CreatureSize>> = LazyLock::new(|| {
            let seeds: Seeds = serde_json::from_str(include_str!("../bestiary_starters.json"))
                .expect("all starter species declare their size");
            seeds
                .creatures
                .into_iter()
                .map(|seed| (seed.id, seed.size))
                .collect()
        });
        SIZES.get(id).copied().unwrap_or_default()
    }
}
