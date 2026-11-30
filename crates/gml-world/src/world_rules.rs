use gml_types::Ruleset;
use serde_json::{json, Value};

use crate::{fate::FateState, World};

impl World {
    pub fn ruleset(&self) -> Ruleset {
        if self.fate.is_some() {
            Ruleset::FateCondensed
        } else {
            Ruleset::DndLegacy
        }
    }

    pub fn ruleset_id(&self) -> &'static str {
        self.ruleset().id()
    }

    pub fn activate_fate(&mut self, seed: &Value) -> Result<(), String> {
        let fate = FateState::from_seed(seed)?;
        let view = fate.player_view();
        if let Some(name) = view.pointer("/player_character/name").and_then(Value::as_str) {
            self.player_character.name = name.to_owned();
        }
        self.fate = Some(fate);
        Ok(())
    }

    pub fn fate_character_export(&self) -> Value {
        let pc = &self.player_character;
        json!({
            "name": pc.name, "pronouns": pc.pronouns, "background": pc.background,
            "age": pc.age, "physical_type": pc.physical_type,
            "distinctive_features": pc.distinctive_features, "current_appearance": self.visual_appearance("player", &pc.current_appearance),
            "life_status": pc.life_status, "life_status_note": pc.life_status_note,
            "condition": pc.condition, "personality": pc.personality, "values": pc.values,
            "inventory": pc.inventory, "equipment": pc.equipment, "card_revision": pc.card_revision
        })
    }
}
