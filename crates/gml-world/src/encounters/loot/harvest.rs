use super::{legacy_quality, validate_items, DropItem};
use crate::bestiary::CreatureSize;
use crate::economy::{material, Material};
use crate::encounters::{trophy, CreatureInstance};
use crate::World;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn harvest_limit(part: &Material, size: CreatureSize) -> Result<u16, String> {
    if !matches!(
        part.family.as_str(),
        "hide" | "plate" | "part" | "bone" | "organic" | "organ" | "plant" | "fiber"
    ) && part.code != "membrane"
    {
        return Err("Harvest only physical body parts. Use defeat for special trophies, equipment and world drops".into());
    }
    if matches!(part.code.as_str(), "scale" | "scute") {
        match size {
            CreatureSize::Large => return Ok(32),
            CreatureSize::Huge => return Ok(64),
            CreatureSize::Gargantuan => return Ok(128),
            _ => {}
        }
    }
    Ok(trophy::limit(&part.code, &part.unit, size))
}

fn part_group(code: &str) -> &str {
    match code {
        "hide" | "scute" | "scale" | "chitin" => "hide",
        _ => code,
    }
}

impl World {
    fn defeated_here(&self, creature: &CreatureInstance) -> bool {
        !creature.active
            && creature.visible
            && creature.loot.is_some()
            && creature.place_id == self.encounter_place_id()
    }

    fn remains_summary(&self, creature: &CreatureInstance) -> Value {
        let mut row = json!({
            "id":creature.id, "name":creature.name, "size":creature.template.size,
            "remains":creature.remains
        });
        if let Some(state) = &self.narrative {
            row["conditions"] = json!(state.conditions(&creature.id, "gm"));
        }
        row
    }

    pub fn local_remains(&self) -> Vec<Value> {
        self.creatures
            .values()
            .filter(|c| self.defeated_here(c))
            .map(|c| self.remains_summary(c))
            .collect()
    }

    pub fn inspect_remains(&self, id: &str) -> Option<Value> {
        let c = self.creatures.get(id).filter(|c| self.defeated_here(c))?;
        let mut row = self.remains_summary(c);
        let mut template = (*c.template).clone();
        template.image.clear();
        row["template"] = json!(template);
        row["loot"] = json!(c.loot);
        Some(row)
    }

    pub fn harvest_creature(&mut self, id: &str, parts: &Value) -> Result<Value, String> {
        let creature = self
            .creatures
            .get(id)
            .filter(|c| self.defeated_here(c))
            .ok_or("Harvest requires a revealed creature already defeated at this location")?;
        let remains = &creature.remains;
        if let Some(reason) = &remains.unavailable_reason {
            return Err(format!("No recoverable remains: {reason}"));
        }
        let card = &creature.template;
        let quality = card
            .loot_quality
            .unwrap_or_else(|| legacy_quality(card.strength));
        let mut parts: Vec<DropItem> =
            serde_json::from_value(parts.clone()).map_err(|e| e.to_string())?;
        if parts.is_empty() {
            return Err("Specify the intact parts the player is harvesting".into());
        }
        for item in &mut parts {
            item.hide
                .get_or_insert(item.material.as_deref() == Some("hide"));
        }
        validate_items(&parts, true)?;
        let mut groups = BTreeSet::new();
        let mut drops = Vec::new();
        let mut already_recovered = Vec::new();
        for item in &mut parts {
            let code = item
                .material
                .as_deref()
                .ok_or("Supply a physical material code for each part")?;
            if item.quality.is_some() {
                return Err("Harvested parts inherit their source quality".into());
            }
            let limit = harvest_limit(material(code)?, card.size)?;
            if item.quantity.unwrap_or(1) > limit {
                return Err(format!(
                    "At most {limit} units of {code} from a creature this size"
                ));
            }
            if remains.lost_materials.contains(code) {
                return Err(format!("{code} was destroyed in this encounter"));
            }
            if !groups.insert(part_group(code)) {
                return Err("Group each part into one lot. A whole covering and its pieces share one source".into());
            }
            let mut remaining = item.quantity.unwrap_or(1);
            for prior in remains
                .claimed
                .iter()
                .filter(|part| part_group(&part.material) == part_group(code))
            {
                already_recovered.push(prior.clone());
                remaining = if prior.material == code {
                    remaining.saturating_sub(prior.quantity)
                } else {
                    0
                };
            }
            if remaining > 0 {
                item.quantity = Some(remaining);
                drops.push((&*item, quality, format!("harvest_{id}_{code}")));
            }
        }
        let (items, materials) = self.place_drops(id, drops.into_iter())?;
        Ok(
            json!({"harvested":id,"items":items,"materials":materials,"already_recovered":already_recovered}),
        )
    }
}
