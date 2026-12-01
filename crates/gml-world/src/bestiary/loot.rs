use serde::{Deserialize, Serialize};

pub const STANDARD_CREATURE_TYPES: [&str; 14] = [
    "aberration",
    "beast",
    "celestial",
    "construct",
    "dragon",
    "elemental",
    "fey",
    "fiend",
    "giant",
    "humanoid",
    "monstrosity",
    "ooze",
    "plant",
    "undead",
];

pub(super) fn valid_creature_type(key: &str) -> bool {
    key.len() <= 64
        && key.starts_with(|c: char| c.is_ascii_lowercase())
        && key.split('_').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LootQuality {
    Junk,
    Common,
    Uncommon,
    Rare,
    Epic,
    Legendary,
    Divine,
}

impl LootQuality {
    pub const ALL: [Self; 7] = [
        Self::Junk,
        Self::Common,
        Self::Uncommon,
        Self::Rare,
        Self::Epic,
        Self::Legendary,
        Self::Divine,
    ];

    pub fn rank(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LootType {
    None,
    NaturalTrophy,
    Equipment,
    Artifact,
    Material,
    Treasure,
}

impl LootType {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::NaturalTrophy,
        Self::Equipment,
        Self::Artifact,
        Self::Material,
        Self::Treasure,
    ];
}
