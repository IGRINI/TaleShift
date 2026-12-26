use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ruleset {
    #[serde(rename = "dnd_legacy")]
    DndLegacy,
    #[default]
    #[serde(rename = "narrative_v1")]
    Narrative,
}

impl Ruleset {
    pub const LEGACY_DISABLED: &'static str = "The legacy D&D ruleset is disabled.";

    pub fn allows_npc_profile_field(self, field: &str) -> bool {
        self == Self::DndLegacy
            || !matches!(
                field,
                "saving_throws"
                    | "passive_perception"
                    | "ac"
                    | "hp"
                    | "speed"
                    | "senses"
                    | "languages"
            )
    }

    pub fn action_tool(self) -> Option<&'static str> {
        match self {
            Self::DndLegacy => None,
            Self::Narrative => Some("narrative_action"),
        }
    }

    pub fn allows_character_field(self, field: &str) -> bool {
        if self == Self::DndLegacy {
            return true;
        }
        match field {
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
            | "equipment_slots"
            | "wallet_change"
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
            Self::Narrative => "narrative_v1",
        }
    }

    pub fn parse(id: &str) -> Result<Self, String> {
        match id {
            "dnd_legacy" => Err(Self::LEGACY_DISABLED.into()),
            "narrative_v1" => Ok(Self::Narrative),
            _ => Err(format!("Unsupported ruleset: {id}")),
        }
    }
}
