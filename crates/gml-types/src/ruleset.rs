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
    pub fn action_tool(self) -> Option<&'static str> {
        match self {
            Self::DndLegacy => None,
            Self::FateCondensed => Some("fate_action"),
            Self::Narrative => Some("narrative_action"),
        }
    }

    pub fn allows_character_field(self, field: &str) -> bool {
        if self == Self::DndLegacy {
            return true;
        }
        match field {
            "life_status" | "life_status_note" | "condition" => self == Self::FateCondensed,
            "name"
            | "public_label"
            | "pronouns"
            | "age"
            | "physical_type"
            | "current_appearance"
            | "distinctive_features"
            | "distinctive_features_add"
            | "distinctive_features_remove"
            | "role"
            | "background"
            | "persona"
            | "personality"
            | "values"
            | "habits"
            | "pressure_response"
            | "boundaries"
            | "voice"
            | "goals"
            | "gm_notes"
            | "inventory"
            | "equipment"
            | "inventory_add"
            | "inventory_remove"
            | "equipment_add"
            | "equipment_remove" => true,
            _ => false,
        }
    }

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
