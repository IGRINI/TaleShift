use super::World;
use crate::{
    bestiary::{CreatureSize, LootType},
    canon::ids::DetRng,
    economy::MATERIALS,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Candidate {
    material: String,
    name: String,
    details: String,
    quantity: u16,
    evidence: String,
}

fn offered(code: &str, family: &str) -> bool {
    !matches!(family, "fuel" | "gem" | "metal" | "wood" | "cloth")
        || matches!(
            code,
            "membrane" | "parchment" | "amber" | "quartz" | "living_wood" | "iron"
        )
}

pub(super) fn limit(code: &str, unit: &str, size: CreatureSize) -> u16 {
    match code {
        "hide" | "magic_core" | "gland" => 1,
        "eye" | "horn" | "tusk" => 2,
        _ if unit == "piece" => match size {
            CreatureSize::Tiny => 2,
            CreatureSize::Small => 4,
            _ => 16,
        },
        _ => match size {
            CreatureSize::Tiny => 50,
            CreatureSize::Small => 500,
            CreatureSize::Medium => 5000,
            CreatureSize::Large => 25000,
            _ => 65535,
        },
    }
}

impl World {
    pub fn trophy_context(&self, id: &str) -> Option<(String, Value)> {
        let c = self.creatures.get(id)?;
        if c.place_id != self.encounter_place_id()
            || !c.visible
            || !c.active
            || c.loot.is_some()
            || self.narrative.as_ref().is_some_and(|s| !s.is_taken_out(id))
            || !matches!(
                c.template.loot_type,
                Some(LootType::NaturalTrophy | LootType::Material)
            )
        {
            return None;
        }
        let t = &c.template;
        let mut context = json!({"name":t.name,"id":t.id,"description":t.description,"size":t.size,"facts":t.facts,"type":t.creature_type,
            "loot_type":t.loot_type,"loot_quality":t.loot_quality,"loot_notes":t.loot_notes,"language":self.world_canon.content_locale.code(),
            "world_laws":self.world_canon.world_lore.world_laws});
        let key = format!("v1.{:x}", Sha256::digest(context.to_string()));
        if !self.economy.plans.contains_key(&key) {
            let candidates = MATERIALS.iter().filter(|m| offered(&m.code, &m.family));
            context["materials"] = Value::Object(
                candidates
                    .map(|m| (m.code.clone(), json!(m.unit)))
                    .collect(),
            );
        }
        Some((key, context))
    }

    pub fn trophy_proposal(
        &self,
        id: &str,
        plan: &Value,
        excluded: &[String],
    ) -> Result<Value, String> {
        let c = self.creatures.get(id).ok_or("Missing source creature")?;
        let t = &c.template;
        let options: Vec<Candidate> =
            serde_json::from_value(plan["options"].clone()).map_err(|why| why.to_string())?;
        if !(1..=8).contains(&options.len()) {
            return Err("Expected 1 to 8 alternative trophies".into());
        }
        let mut codes = BTreeSet::new();
        let mut usable = vec![];
        let sources = [
            t.name.as_str(),
            &t.description,
            t.loot_notes.as_deref().unwrap_or(""),
        ];
        for part in options {
            let m = crate::economy::material(&part.material)?;
            if part.evidence.trim().chars().count() < 2
                || !sources
                    .iter()
                    .copied()
                    .chain(t.facts.iter().map(String::as_str))
                    .any(|text| text.contains(&part.evidence))
            {
                return Err("Missing verbatim evidence from the species card".into());
            }
            if !offered(&m.code, &m.family)
                || part.name.is_empty()
                || part.name.chars().count() > 160
                || part.details.trim().is_empty()
                || part.details.chars().count() > 1200
                || part.name.chars().any(char::is_control)
                || part.name.contains(crate::helpers::ITEM_DESC_SEP)
                || crate::wallet::Wallet::parse(&part.name).is_some()
            {
                return Err("Invalid candidate for a species trophy".into());
            }
            if part.quantity == 0
                || part.quantity > limit(&m.code, &m.unit, t.size)
                || !codes.insert(part.material.clone())
            {
                return Err("Invalid or duplicate trophy quantity".into());
            }
            if !excluded.contains(&part.material) {
                usable.push(json!({"material":part.material,"name":part.name,"details":part.details,"quantity":part.quantity,"hide":part.material=="hide"}))
            }
        }
        if usable.is_empty() {
            return Ok(json!({"unavailable_reason":"All suitable parts were lost"}));
        }
        let mut rng = DetRng::from_parts(&[&self.dice_seed.to_string(), "trophy_part", id, &t.id]);
        let index = rng.range(1, usable.len()) - 1;
        Ok(json!({"items":[usable.swap_remove(index)]}))
    }
}
