use gml_types::{ContentLocale, Ruleset};
use serde_json::{json, Value};

use crate::{PlayerCharacter, World};

impl World {
    pub fn new_campaign_for_locale(locale: ContentLocale) -> Self {
        let mut world = Self::from_worldgen_for_locale(&crate::WorldSpec::default(), locale);
        let mut hero = world.character_identity();
        hero["abilities"] = json!(world.player_character.abilities);
        hero["skills"] = json!(world.player_character.skills);
        let npcs: Vec<_> = world
            .npcs
            .values()
            .map(|npc| json!({"id":npc.npc_id,"name":npc.name}))
            .collect();
        world
            .activate_narrative(&json!({"player_character":hero,"npcs":npcs}))
            .expect("generated starting characters have valid Narrative sheets");
        world
    }

    pub fn visual_appearance(&self, id: &str, baseline: &str) -> String {
        self.narrative
            .as_ref()
            .and_then(|state| state.appearance(id))
            .unwrap_or(baseline)
            .to_owned()
    }

    pub fn validate_character_fields(&self, value: &Value) -> Result<(), String> {
        let ruleset = self.ruleset();
        let Some(action) = ruleset.action_tool() else {
            return Ok(());
        };
        let fields = value.as_object().ok_or("fields must be an object")?;
        let rejected: Vec<_> = fields
            .keys()
            .filter(|key| !ruleset.allows_character_field(key))
            .map(String::as_str)
            .collect();
        if rejected.is_empty() {
            return Ok(());
        }
        Err(format!(
            "Card fields unavailable in {}: {}. No fields were applied. Retry the supported card fields separately. Use {action} for ruleset mechanics.",
            ruleset.id(),
            rejected.join(", ")
        ))
    }

    pub(crate) fn update_native_identity(
        &mut self,
        id: &str,
        fields: &Value,
    ) -> Result<(), String> {
        if self.ruleset() == Ruleset::DndLegacy {
            return Ok(());
        }
        if let Some(name) = fields.get("name") {
            if let Some(state) = &mut self.narrative {
                state.rename_actor(id, name)?;
            }
        }
        if let Some(actor) = self.world_canon.actors.get_mut(id) {
            if let Some(label) = fields.get("public_label") {
                actor.public_label = crate::helpers::as_str(label);
            }
        }
        Ok(())
    }

    pub fn ruleset(&self) -> Ruleset {
        if self.narrative.is_some() {
            Ruleset::Narrative
        } else {
            Ruleset::DndLegacy
        }
    }

    pub fn ruleset_id(&self) -> &'static str {
        self.ruleset().id()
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
            origin_site_id: sheet["origin_site_id"].as_str().map(str::to_owned),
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
            wallet: Default::default(),
            inventory: list("inventory"),
            equipment: list("equipment"),
            equipment_slots: Default::default(),
            card_revision: sheet["card_revision"].as_i64().unwrap_or(0).max(0),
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
        self.player_character.restore_wallet(sheet.get("wallet"));
        if let Some(fields) = sheet.as_object() {
            self.player_character.restore_equipment(fields);
        }
        self.reconcile_equipment();
    }

    pub fn character_identity(&self) -> Value {
        let pc = &self.player_character;
        let mut identity = json!({
            "name": pc.name, "pronouns": pc.pronouns, "background": pc.background,
            "age": pc.age, "physical_type": pc.physical_type,
            "distinctive_features": pc.distinctive_features, "current_appearance": pc.current_appearance,
            "life_status": pc.life_status, "life_status_note": pc.life_status_note,
            "condition": pc.condition, "personality": pc.personality, "values": pc.values,
            "wallet": pc.wallet, "inventory": pc.inventory, "equipment": pc.equipment, "card_revision": pc.card_revision
        });
        if let Some(id) = &pc.origin_site_id {
            identity["origin_site_id"] = json!(id);
        }
        if !pc.equipment_slots.is_empty() {
            identity["equipment_slots"] = json!(pc.equipment_slots);
        }
        identity
    }

    pub(crate) fn hero_origin_site(&self) -> Option<&crate::atlas::AtlasSite> {
        self.world_canon
            .atlas
            .as_ref()?
            .site(self.player_character.origin_site_id.as_deref()?)
    }
}
