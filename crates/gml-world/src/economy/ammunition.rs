use super::{Location, World};
use crate::helpers::{item_entry_string, item_head, item_tail};
use serde::Deserialize;
use serde_json::{json, Value};

pub(super) fn is_ammunition(kind: &str) -> bool {
    matches!(kind, "arrow" | "bolt" | "sling_bullet")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AmmunitionUse {
    id: String,
    #[serde(default = "super::single")]
    quantity: u64,
}

pub(crate) struct AmmunitionSpend {
    request: AmmunitionUse,
    inventory_index: usize,
}

impl World {
    pub(super) fn normalize_ammunition_name(&mut self, id: &str) {
        let Some(good) =
            self.economy.items.get(id).filter(|good| {
                good.location == Location::Inventory && is_ammunition(&good.spec.kind)
            })
        else {
            return;
        };
        let Some((base, suffix)) = good.name.rsplit_once(" × ") else {
            return;
        };
        let count = suffix.split_once(" (").map_or(suffix, |(count, _)| count);
        if count.parse::<u64>().ok() != Some(good.spec.quantity) {
            return;
        }
        let label = if self.check_name(base).is_ok() {
            base.to_owned()
        } else {
            let label = format!("{base} ({id})");
            if self.check_name(&label).is_err() {
                return;
            }
            label
        };
        if let Ok(index) = super::trade::index(&self.player_character.inventory, &good.name) {
            let entry = &mut self.player_character.inventory[index];
            *entry = item_entry_string(&label, item_tail(entry));
            self.economy.items.get_mut(id).unwrap().name = label;
        }
    }

    pub fn inventory_for_character_package(&self) -> Vec<String> {
        self.player_character
            .inventory
            .iter()
            .map(|entry| {
                let good = self
                    .economy
                    .owned_id(item_head(entry))
                    .and_then(|id| self.economy.items.get(id));
                if let Some(good) = good.filter(|good| is_ammunition(&good.spec.kind)) {
                    let label = format!("{} × {}", good.name, good.spec.quantity);
                    item_entry_string(&label, item_tail(entry))
                } else {
                    entry.clone()
                }
            })
            .collect()
    }

    pub(crate) fn prepare_ammunition(
        &self,
        request: AmmunitionUse,
    ) -> Result<AmmunitionSpend, String> {
        let good = self
            .economy
            .items
            .get(&request.id)
            .filter(|good| good.location == Location::Inventory && is_ammunition(&good.spec.kind))
            .ok_or("Unknown ammunition in inventory. Use economy inventory for lot IDs.")?;
        if request.quantity == 0 || request.quantity > good.spec.quantity {
            return Err(format!("Ammunition available: {}.", good.spec.quantity));
        }
        let inventory_index = super::trade::index(&self.player_character.inventory, &good.name)?;
        Ok(AmmunitionSpend {
            request,
            inventory_index,
        })
    }

    pub(crate) fn spend_ammunition(&mut self, spend: AmmunitionSpend) -> Value {
        let AmmunitionUse { id, quantity } = spend.request;
        let good = self.economy.items.get_mut(&id).unwrap();
        let previous = good.spec.quantity;
        let remaining = previous - quantity;
        if remaining == 0 {
            self.economy.items.remove(&id);
            self.player_character
                .inventory
                .remove(spend.inventory_index);
        } else {
            good.spec.quantity = remaining;
            if let Some(basis) = &mut good.basis {
                *basis -= super::trade::split_value(*basis, quantity, previous);
            }
        }
        json!({"id": id, "consumed": quantity, "remaining": remaining})
    }

    pub(super) fn consume_ammunition(&mut self, id: &str, quantity: u64) -> Result<Value, String> {
        let spend = self.prepare_ammunition(AmmunitionUse {
            id: id.into(),
            quantity,
        })?;
        let mut result = self.spend_ammunition(spend);
        result["ammunition"] = json!(true);
        Ok(result)
    }
}
