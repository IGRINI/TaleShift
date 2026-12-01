use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ruleset {
    #[default]
    #[serde(rename = "dnd_legacy")]
    DndLegacy,
    #[serde(rename = "fate_condensed_v1")]
    FateCondensed,
    #[serde(rename = "narrative_v1")]
    Narrative,
}

impl Ruleset {
    pub fn id(self) -> &'static str {
        match self {
            Self::DndLegacy => "dnd_legacy",
            Self::FateCondensed => "fate_condensed_v1",
            Self::Narrative => "narrative_v1",
        }
    }

    pub fn parse(id: &str) -> Result<Self, String> {
        match id {
            "dnd_legacy" => Ok(Self::DndLegacy),
            "fate_condensed_v1" => Ok(Self::FateCondensed),
            "narrative_v1" => Ok(Self::Narrative),
            _ => Err(format!("Unsupported ruleset: {id}")),
        }
    }
}
