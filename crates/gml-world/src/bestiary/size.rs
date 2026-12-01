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
            Self::Tiny => "tiny, miniature in physical scale",
            Self::Small => "small in physical scale",
            Self::Medium => "medium in physical scale",
            Self::Large => "large in physical scale",
            Self::Huge => "huge in physical scale",
            Self::Gargantuan => "gargantuan, colossal in physical scale",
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
