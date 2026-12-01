use gml_types::Ruleset;
use serde_json::{json, Value};

use crate::{fate::FateState, PlayerCharacter, World};

impl World {
    pub fn allows_character_fields(&self, value: &Value) -> bool {
        if self.narrative.is_some() && ["condition","life_status","life_status_note"].iter().any(|key|value.get(*key).is_some()){
            return false;
        }
        self.ruleset() == Ruleset::DndLegacy
            || value.as_object().is_some_and(|fields| {
                fields.keys().all(|field| {
                    matches!(
                        field.as_str(),
                        "current_appearance"
                            | "age"
                            | "distinctive_features"
                            | "physical_type"
                            | "background"
                            | "pronouns"
                            | "life_status"
                            | "life_status_note"
                            | "condition"
                            | "personality"
                            | "values"
                            | "habits"
                            | "appearance_review_hours"
                            | "persona"
                            | "role"
                            | "voice"
                            | "goals"
                            | "gm_notes"
                            | "inventory"
                            | "equipment"
                    )
                })
            })
    }

    pub fn ruleset(&self) -> Ruleset {
        if self.narrative.is_some() {
            Ruleset::Narrative
        } else if self.fate.is_some() {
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
        if let Some(story) = &self.story_ref {
            self.story_id = story.id.clone();
        }
        let view = fate.player_view();
        let seed = seed.get("fate").unwrap_or(seed);
        let sheet = seed
            .get("player_character")
            .or_else(|| seed.get("player"))
            .unwrap_or(&Value::Null);
        self.set_native_identity(sheet, view["player_character"]["name"].as_str().unwrap_or_default());
        self.narrative = None;
        self.fate = Some(fate);
        Ok(())
    }

    pub(crate) fn set_native_identity(&mut self, sheet: &Value, name: &str) {
        let text = |key: &str| sheet[key].as_str().unwrap_or_default().to_owned();
        let list = |key: &str| {
            sheet[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        };
        self.player_character = PlayerCharacter {
            name: name.to_owned(),
            pronouns: sheet["pronouns"].as_str().unwrap_or("OTHER").to_owned(),
            background: text("background"),
            age: text("age"),
            physical_type: text("physical_type"),
            distinctive_features: text("distinctive_features"),
            current_appearance: text("current_appearance"),
            life_status: sheet["life_status"].as_str().unwrap_or("alive").to_owned(),
            life_status_note: text("life_status_note"),
            condition: text("condition"),
            personality: text("personality"),
            values: text("values"),
            gm_notes: text("gm_notes"),
            inventory: list("inventory"),
            equipment: list("equipment"),
            card_revision: 0,
            class_role: String::new(),
            level: None,
            abilities: Default::default(),
            skills: Default::default(),
            saving_throws: Default::default(),
            passive_perception: None,
            ac: Value::Null,
            hp: Default::default(),
            speed: String::new(),
            senses: String::new(),
            languages: String::new(),
            features: Vec::new(),
            spells: Vec::new(),
            spell_slots: Default::default(),
            spell_slots_max: Default::default(),
            concentration: String::new(),
        };
    }

    pub fn fate_character_export(&self) -> Value {
        let mut result = self.fate_character_baseline();
        result["current_appearance"] =
            json!(self.visual_appearance("player", &self.player_character.current_appearance));
        result
    }

    pub fn fate_character_baseline(&self) -> Value {
        let pc = &self.player_character;
        json!({
            "name": pc.name, "pronouns": pc.pronouns, "background": pc.background,
            "age": pc.age, "physical_type": pc.physical_type,
            "distinctive_features": pc.distinctive_features, "current_appearance": pc.current_appearance,
            "life_status": pc.life_status, "life_status_note": pc.life_status_note,
            "condition": pc.condition, "personality": pc.personality, "values": pc.values,
            "inventory": pc.inventory, "equipment": pc.equipment, "card_revision": pc.card_revision
        })
    }
}
