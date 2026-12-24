mod ammunition;
mod catalog;
mod trade;
use crate::{
    bestiary::{CreatureSize, LootQuality},
    helpers::item_head,
    World,
};
pub use catalog::{
    catalog, find_recipe, hide_area, material, Estimate, Material, CHARMS, MATERIALS, RECIPES,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) use ammunition::AmmunitionUse;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wear {
    #[default]
    New,
    Worn,
    Damaged,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    #[default]
    Ordinary,
    Master,
}

fn single() -> u64 {
    1
}
fn raw() -> String {
    "raw".into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub material: String,
    #[serde(default = "raw")]
    pub kind: String,
    #[serde(default = "single")]
    pub quantity: u64,
    #[serde(default)]
    pub grade: Grade,
    #[serde(default)]
    pub wear: Wear,
    #[serde(default)]
    pub enchantments: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub species_id: String,
    pub creature_id: String,
    pub size: CreatureSize,
    pub part: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Location {
    Scene,
    Inventory,
    Equipment,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Good {
    pub name: String,
    pub spec: Spec,
    pub quality: LootQuality,
    pub source: Option<Source>,
    pub location: Location,
    pub basis: Option<u64>,
}

impl Good {
    pub fn estimate(&self) -> Result<Estimate, String> {
        self.spec.quote(
            self.quality,
            self.source.as_ref().map(|s| s.size),
            self.basis,
        )
    }

    pub fn view(&self, id: &str) -> Result<Value, String> {
        let mut data = json!(self);
        data["id"] = json!(id);
        data["equip_slots"] = json!(crate::equipment::recipe_slots(&self.spec.kind));
        if ammunition::is_ammunition(&self.spec.kind) {
            data["ammunition"] = json!(true);
        }
        data["material_ru"] = json!(material(&self.spec.material)?.ru);
        data["estimate"] = json!(self.estimate()?);
        Ok(data)
    }

    pub fn trophy(
        name: String,
        material: &str,
        quantity: u64,
        quality: LootQuality,
        source: Source,
        wear: Wear,
    ) -> Result<Self, String> {
        let good = Self {
            name,
            spec: Spec {
                material: material.into(),
                kind: raw(),
                quantity,
                grade: Grade::Ordinary,
                wear,
                enchantments: vec![],
            },
            quality,
            source: Some(source),
            location: Location::Scene,
            basis: None,
        };
        good.estimate()?;
        Ok(good)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Economy {
    pub items: BTreeMap<String, Good>,
    pub plans: BTreeMap<String, Value>,
    serial: u64,
    receipts: Vec<(String, String, Value)>,
}

impl Economy {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
            && self.plans.is_empty()
            && self.receipts.is_empty()
            && self.serial == 0
    }
    pub fn validate(&self) -> Result<(), String> {
        for g in self.items.values() {
            g.estimate()?;
        }
        Ok(())
    }

    pub fn owned_id(&self, name: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|(_, g)| {
                g.location != Location::Scene && g.name.to_lowercase() == name.to_lowercase()
            })
            .map(|(k, _)| k.as_str())
    }
    pub fn held(&self) -> impl Iterator<Item = (&String, &Good)> {
        self.items
            .iter()
            .filter(|(_, g)| g.location != Location::Scene)
    }
    pub fn project(&self, sheet: &mut Value) {
        let rows: Vec<_> = self.held().filter_map(|(id, g)| g.view(id).ok()).collect();
        if !rows.is_empty() {
            sheet["goods"] = json!(rows);
        }
    }

    pub fn bonuses(&self, ability: &str, skill: Option<&str>) -> Vec<(String, String, i16)> {
        let mut bonuses = BTreeMap::new();
        for (id, g) in self
            .held()
            .filter(|(_, g)| g.location == Location::Equipment)
        {
            let Ok(price) = g.estimate() else { continue };
            let Ok(recipe) = find_recipe(&g.spec.kind) else {
                continue;
            };
            if price.skill_edge != 0
                && skill.is_some_and(|s| recipe.skills.contains(&s.trim().to_lowercase().as_str()))
            {
                bonuses
                    .entry("skill")
                    .or_insert((id.clone(), g.name.clone(), price.skill_edge));
            }
            for effect in price.effects {
                if effect.ability == Some(ability) {
                    bonuses.entry(effect.code).or_insert((
                        format!("{id}.{}", effect.code),
                        g.name.clone(),
                        1,
                    ));
                }
            }
        }
        bonuses.into_values().collect()
    }
}

impl World {
    pub fn restore_economy(&mut self, saved: &Value) -> Result<(), String> {
        let data: Economy = serde_json::from_value(saved.clone()).map_err(|e| e.to_string())?;
        data.validate()?;
        self.economy = data;
        self.reconcile_equipment();
        self.reconcile_goods();
        let ids: Vec<_> = self.economy.items.keys().cloned().collect();
        for id in ids {
            self.normalize_ammunition_name(&id);
        }
        Ok(())
    }

    pub(crate) fn preserve_goods(&mut self, place: &str, next: &mut Vec<crate::SceneItem>) {
        if self.economy.items.is_empty() {
            return;
        }
        let kept = |item: &&crate::SceneItem| {
            self.economy
                .items
                .get(&item.item_id)
                .is_some_and(|g| g.location == Location::Scene && g.name == item.name)
        };
        let current: Vec<_> = self.scene.items.iter().filter(kept).cloned().collect();
        let same = place == self.scene.location_id;
        if !same && !current.is_empty() {
            self.place_items
                .insert(self.scene.location_id.clone(), self.scene.items.clone());
        }
        let existing = if same {
            current
        } else {
            self.place_items
                .get(place)
                .into_iter()
                .flatten()
                .filter(kept)
                .cloned()
                .collect()
        };
        next.retain(|i| {
            !self.economy.items.contains_key(&i.item_id)
                && !existing
                    .iter()
                    .any(|e| e.name.eq_ignore_ascii_case(&i.name))
        });
        next.extend(existing);
    }

    pub(crate) fn reconcile_goods(&mut self) {
        let pc = &self.player_character;
        self.economy.items.retain(|_, g| {
            let list = match g.location {
                Location::Scene => return true,
                Location::Inventory => &pc.inventory,
                Location::Equipment => &pc.equipment,
            };
            list.iter().any(|entry| item_head(entry) == g.name)
        });
    }

    pub fn goods_view(&self) -> Value {
        Value::Array(
            self.economy
                .held()
                .filter_map(|(id, g)| g.view(id).ok())
                .collect(),
        )
    }

    pub fn economy_summary(&self) -> String {
        let mut lines = vec![];
        for (id, g) in self.economy.held() {
            if let Ok(p) = g.estimate() {
                lines.push(format!(
                    "{} {} [{} {} ×{}] {:?}, buy/sell bronze {}/{}{}",
                    id,
                    g.name,
                    g.spec.material,
                    g.spec.kind,
                    g.spec.quantity,
                    g.location,
                    p.buy_bronze,
                    p.sell_bronze,
                    if p.effects.is_empty() {
                        String::new()
                    } else {
                        format!(
                            ", {}",
                            p.effects
                                .into_iter()
                                .map(|e| e.effect)
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                ));
            }
        }
        lines.join("\n")
    }
}
