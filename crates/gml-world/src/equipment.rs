use crate::{
    economy::{find_recipe, Economy, Location},
    helpers::{item_head, item_tail},
    wallet::Wallet,
    PlayerCharacter, World,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Head,
    Body,
    Legs,
    Gloves,
    Amulet,
    #[serde(rename = "ring_1")]
    Ring1,
    #[serde(rename = "ring_2")]
    Ring2,
    MainHand,
    OffHand,
    BothHands,
    Back,
    Feet,
    Shirt,
}

use Slot::*;

pub const SLOTS: &[Slot] = &[
    Head, Body, Legs, Gloves, Amulet, Ring1, Ring2, MainHand, OffHand, BothHands, Back, Feet, Shirt,
];

pub type EquipmentSlots = BTreeMap<Slot, String>;

impl Slot {
    fn conflicts(self, other: Slot) -> bool {
        self == other
            || matches!(
                (self, other),
                (BothHands, MainHand | OffHand) | (MainHand | OffHand, BothHands)
            )
    }

    fn free(self, worn: &EquipmentSlots) -> bool {
        !worn.keys().any(|slot| self.conflicts(*slot))
    }
}

pub fn read_slots(value: Option<&Value>) -> Result<EquipmentSlots, String> {
    let Some(value) = value else {
        return Ok(EquipmentSlots::new());
    };
    let mut slots: EquipmentSlots = serde_json::from_value(value.clone())
        .map_err(|e| format!("Invalid equipment_slots: {e}"))?;
    let mut seen = BTreeSet::new();
    for entry in slots.values_mut() {
        *entry = entry.trim().to_owned();
        if item_head(entry).is_empty() || Wallet::parse(entry).is_some() || !seen.insert(key(entry))
        {
            return Err("Each equipment slot needs a distinct item name. Omit empty slots.".into());
        }
    }
    if slots.contains_key(&BothHands)
        && (slots.contains_key(&MainHand) || slots.contains_key(&OffHand))
    {
        return Err("Use both_hands for one two-handed weapon or main_hand and off_hand for separate items.".into());
    }
    Ok(slots)
}

fn key(entry: &str) -> String {
    item_head(entry).to_lowercase()
}

fn find(list: &[String], name: &str) -> Option<usize> {
    let name = key(name);
    list.iter().position(|v| key(v) == name)
}

const RINGS: &[Slot] = &[Ring1, Ring2];
const HANDS: &[Slot] = &[MainHand, OffHand];
const VERSATILE: &[Slot] = &[MainHand, OffHand, BothHands];

pub fn recipe_slots(kind: &str) -> &'static [Slot] {
    match find_recipe(kind).map(|r| r.slot) {
        Ok("hand")
            if matches!(
                kind,
                "sword" | "spear" | "staff" | "hammer" | "axe" | "pickaxe"
            ) =>
        {
            VERSATILE
        }
        Ok("hand") => HANDS,
        Ok("both_hands") => &[BothHands],
        Ok("shield") => &[OffHand],
        Ok("head") => &[Head],
        Ok("body") => &[Body],
        Ok("legs") => &[Legs],
        Ok("gloves") => &[Gloves],
        Ok("neck") => &[Amulet],
        Ok("ring") => RINGS,
        Ok("feet") => &[Feet],
        Ok("shirt") => &[Shirt],
        Ok("back") => &[Back],
        _ => &[],
    }
}

fn suggested_slots(entry: &str) -> &'static [Slot] {
    let name = key(entry);
    let words = name.split(|c: char| !c.is_alphanumeric());
    let mut weapon = None;
    for word in words {
        match word {
            "кольцо" | "перстень" | "печатка" | "ring" | "signet" => {
                return RINGS
            }
            "шлем" | "шляпа" | "каска" | "капюшон" | "шапка" | "helmet" | "helm" | "hat"
            | "hood" => return &[Head],
            "штаны"
            | "брюки"
            | "поножи"
            | "наголенники"
            | "greaves"
            | "trousers"
            | "pants"
            | "leggings" => return &[Legs],
            "перчатки" | "рукавицы" | "краги" | "gloves" | "gauntlets" => {
                return &[Gloves]
            }
            "амулет" | "кулон" | "ожерелье" | "медальон" | "amulet" | "necklace" | "pendant" => {
                return &[Amulet]
            }
            "кираса" | "куртка" | "доспехи" | "доспех" | "броня" | "кольчуга" | "жилет"
            | "платье" | "armor" | "armour" | "coat" | "jacket" | "cuirass" | "dress"
            | "chainmail" | "vest" => return &[Body],
            "рубаха" | "рубашка" | "туника" | "tunic" | "shirt" => {
                return &[Shirt]
            }
            "плащ" | "мантия" | "накидка" | "cloak" | "cape" | "robe" | "mantle" => {
                return &[Back]
            }
            "сапоги" | "ботинки" | "башмаки" | "обувь" | "boots" | "shoes" => {
                return &[Feet]
            }
            "щит" | "баклер" | "shield" | "buckler" => return &[OffHand],
            "лук" | "арбалет" | "двуручник" | "двуручный" | "двуручная" | "bow" | "crossbow"
            | "longbow" | "greatsword" | "shortbow" => return &[BothHands],
            "кинжал" | "нож" | "рапира" | "сабля" | "dagger" | "knife" | "rapier"
            | "shortsword" => weapon = Some(HANDS),
            "меч" | "топор" | "молот" | "посох" | "копьё" | "копье" | "sword" | "staff"
            | "spear" | "axe" | "hammer" => weapon = Some(VERSATILE),
            _ => {}
        }
    }
    if name.contains("two-handed") {
        return &[BothHands];
    }
    weapon.unwrap_or_default()
}

fn choose_slot(
    allowed: &[Slot],
    requested: Option<Slot>,
    worn: &EquipmentSlots,
) -> Result<Slot, String> {
    if let Some(slot) = requested {
        if allowed.contains(&slot) {
            return Ok(slot);
        }
        return Err(format!("Incompatible slot. Allowed: {}", json!(allowed)));
    }
    match allowed {
        [] => Err("Not equippable".into()),
        [slot] => Ok(*slot),
        _ if worn.contains_key(&BothHands) && allowed.contains(&MainHand) => Ok(MainHand),
        _ => allowed
            .iter()
            .copied()
            .find(|s| s.free(worn))
            .ok_or_else(|| format!("Choose which occupied slot to replace: {}", json!(allowed))),
    }
}

impl PlayerCharacter {
    pub(crate) fn equipment_choices(&self) -> BTreeMap<&str, &'static [Slot]> {
        self.inventory
            .iter()
            .chain(&self.equipment)
            .filter_map(|entry| {
                let slots = suggested_slots(entry);
                (!slots.is_empty()).then_some((item_head(entry), slots))
            })
            .collect()
    }

    pub(crate) fn apply_equipment_changes(
        &mut self,
        before: &Self,
        economy: &Economy,
    ) -> Result<(), String> {
        if self.equipment == before.equipment {
            if self
                .inventory
                .iter()
                .any(|entry| find(&self.equipment, entry).is_some())
            {
                return Err("Item already equipped. Use economy unequip.".into());
            }
            return Ok(());
        }
        let next = std::mem::replace(&mut self.equipment, before.equipment.clone());
        for entry in &before.equipment {
            if find(&next, entry).is_none() {
                self.stow(entry)?;
            }
        }
        for mut entry in next {
            if let Some(i) = find(&self.equipment, &entry) {
                self.equipment[i] = entry;
                continue;
            }
            let original = find(&self.inventory, &entry)
                .map(|i| self.inventory.remove(i))
                .or_else(|| find(&before.inventory, &entry).map(|i| before.inventory[i].clone()));
            if let Some(existing) = original.filter(|s| !item_tail(s).is_empty()) {
                entry = existing;
            }
            let choices = suggested_slots(&entry);
            let target = if choices.is_empty() {
                None
            } else {
                Some(choose_slot(choices, None, &self.equipment_slots)?)
            };
            for old in self.wear(entry, target)? {
                if economy.owned_id(item_head(&old)).is_some() {
                    return Err("This would displace a registered item. Use economy equip.".into());
                }
            }
        }
        self.inventory
            .retain(|entry| find(&self.equipment, entry).is_none());
        Ok(())
    }

    pub(crate) fn register_slot(&mut self, name: &str, kind: &str) -> Result<(), String> {
        let allowed = recipe_slots(kind);
        let current = self
            .equipment_slots
            .iter()
            .find_map(|(&s, v)| (key(v) == key(name)).then_some(s));
        if current.is_some_and(|s| allowed.contains(&s)) {
            return Ok(());
        }
        let slot = allowed
            .iter()
            .find(|s| s.free(&self.equipment_slots))
            .ok_or("No compatible slot. Unequip before appraisal.")?;
        self.equipment_slots.retain(|_, v| key(v) != key(name));
        self.equipment_slots.insert(*slot, name.into());
        Ok(())
    }

    pub fn restore_equipment(&mut self, sheet: &serde_json::Map<String, Value>) {
        self.equipment_slots = read_slots(sheet.get("equipment_slots")).unwrap_or_default();
        if !sheet.contains_key("equipment") && self.equipment.is_empty() {
            self.equipment
                .extend(self.equipment_slots.values().cloned());
        }
        let mut seen = BTreeSet::new();
        self.equipment.retain(|entry| seen.insert(key(entry)));
        self.assign_slots(&Economy::default());
    }

    fn split_outfits(&mut self, economy: &Economy) {
        for i in (0..self.equipment.len()).rev() {
            let entry = &self.equipment[i];
            let Some((a, b)) = entry
                .split_once(" и ")
                .or_else(|| entry.split_once(" and "))
            else {
                continue;
            };
            if !item_tail(entry).is_empty()
                || economy.owned_id(entry).is_some()
                || !matches!(
                    (suggested_slots(a), suggested_slots(b)),
                    ([Shirt], [Legs]) | ([Legs], [Shirt])
                )
                || [a, b].iter().any(|name| {
                    find(&self.equipment, name).is_some() || find(&self.inventory, name).is_some()
                })
            {
                continue;
            }
            let pieces = [a.trim().to_owned(), b.trim().to_owned()];
            self.equipment.splice(i..=i, pieces);
        }
    }

    fn assign_slots(&mut self, economy: &Economy) -> Vec<String> {
        let hints = std::mem::take(&mut self.equipment_slots);
        let mut entries: Vec<_> = self.equipment.iter().collect();
        let hint = |entry: &str| {
            hints
                .iter()
                .find_map(|(&s, e)| (key(e) == key(entry)).then_some(s))
        };
        entries.sort_by_key(|e| (economy.owned_id(item_head(e)).is_none(), hint(e).is_none()));
        let mut overflow = Vec::new();
        for entry in entries {
            let name = item_head(entry);
            let catalog = economy
                .owned_id(name)
                .map(|id| recipe_slots(&economy.items[id].spec.kind));
            let allowed = catalog.unwrap_or_else(|| suggested_slots(entry));
            let slot = hint(entry)
                .filter(|s| {
                    catalog.is_none_or(|slots| slots.contains(s)) && s.free(&self.equipment_slots)
                })
                .or_else(|| {
                    allowed
                        .iter()
                        .copied()
                        .find(|s| s.free(&self.equipment_slots))
                });
            if let Some(slot) = slot {
                self.equipment_slots.insert(slot, name.into());
            } else if !allowed.is_empty() || catalog.is_some() {
                overflow.push(name.to_owned());
            }
        }
        overflow
    }

    pub fn worn_appearance(&self) -> Value {
        let mut worn = json!({});
        let mut other = Vec::new();
        for entry in &self.equipment {
            if let Some((slot, _)) = self
                .equipment_slots
                .iter()
                .find(|(_, v)| key(v) == key(entry))
            {
                worn[json!(slot).as_str().unwrap()] = json!(entry);
            } else {
                other.push(entry);
            }
        }
        if !other.is_empty() {
            worn["other"] = json!(other);
        }
        worn
    }

    fn stow(&mut self, name: &str) -> Result<String, String> {
        let pos = find(&self.equipment, name).ok_or("Item is not equipped")?;
        let entry = self.equipment.remove(pos);
        self.equipment_slots.retain(|_, v| key(v) != key(&entry));
        if let Some(i) = find(&self.inventory, &entry) {
            self.inventory[i] = entry.clone();
        } else {
            self.inventory.push(entry.clone());
        }
        Ok(entry)
    }

    fn wear(&mut self, entry: String, slot: Option<Slot>) -> Result<Vec<String>, String> {
        let mut removed = Vec::new();
        if let Some(slot) = slot {
            let old: Vec<_> = self
                .equipment_slots
                .iter()
                .filter(|(other, _)| slot.conflicts(**other))
                .map(|(_, v)| v.clone())
                .collect();
            for name in old {
                removed.push(self.stow(&name)?);
            }
            self.equipment_slots.insert(slot, item_head(&entry).into());
        }
        self.equipment.push(entry);
        Ok(removed)
    }
}

impl World {
    pub fn reconcile_equipment(&mut self) {
        let pc = &mut self.player_character;
        for entry in &mut pc.equipment {
            if let Some(i) = find(&pc.inventory, entry) {
                let carried = &pc.inventory[i];
                if item_tail(entry).is_empty() && !item_tail(carried).is_empty() {
                    *entry = carried.clone();
                }
                self.economy
                    .set_location(item_head(entry), Location::Equipment);
            }
        }
        pc.inventory
            .retain(|entry| find(&pc.equipment, entry).is_none());
        pc.split_outfits(&self.economy);
        for name in pc.assign_slots(&self.economy) {
            if pc.stow(&name).is_ok() {
                self.economy.set_location(&name, Location::Inventory);
            }
        }
    }

    pub(crate) fn change_equipment(
        &mut self,
        id: &str,
        name: &str,
        slot: Option<Slot>,
        equip: bool,
    ) -> Result<Value, String> {
        let good = if id.is_empty() {
            self.economy
                .owned_id(item_head(name))
                .map(|k| &self.economy.items[k])
        } else {
            Some(
                self.economy
                    .items
                    .get(id)
                    .filter(|g| g.location != Location::Scene)
                    .ok_or("Unknown owned item")?,
            )
        };
        if !name.is_empty() && good.is_some_and(|g| key(&g.name) != key(name)) {
            return Err("The item id and name do not match".into());
        }
        let name = good.map(|g| g.name.as_str()).unwrap_or(name);
        let pc = &mut self.player_character;
        if item_head(name).is_empty() {
            return Err("Supply an owned item id or name".into());
        }
        let target_name = key(name);
        let matches = pc
            .inventory
            .iter()
            .chain(&pc.equipment)
            .filter(|entry| key(entry) == target_name)
            .count();
        if matches > 1 {
            return Err("Ambiguous item. Give distinct names to different items.".into());
        }
        let mut displaced = vec![];
        let entry = if equip {
            if find(&pc.equipment, name).is_some() {
                if slot.is_none()
                    || slot
                        .and_then(|s| pc.equipment_slots.get(&s))
                        .is_some_and(|entry| key(entry) == key(name))
                {
                    return Err("Already equipped. Specify a different slot to change grip.".into());
                }
                pc.stow(name)?;
            }
            let pos = find(&pc.inventory, name).ok_or("Choose an existing item in inventory")?;
            let entry = &pc.inventory[pos];
            let allowed = good
                .map(|g| recipe_slots(&g.spec.kind))
                .unwrap_or_else(|| suggested_slots(entry));
            let target = if good.is_none() && allowed.is_empty() {
                slot.ok_or("Specify a slot for this item")?
            } else {
                choose_slot(allowed, slot, &pc.equipment_slots)?
            };
            let entry = pc.inventory.remove(pos);
            displaced = pc.wear(entry.clone(), Some(target))?;
            entry
        } else {
            pc.stow(name)?
        };
        let location = if equip {
            Location::Equipment
        } else {
            Location::Inventory
        };
        for old in &displaced {
            self.economy
                .set_location(item_head(old), Location::Inventory);
        }
        self.economy.set_location(item_head(&entry), location);
        let item = if let Some(id) = self.economy.owned_id(item_head(&entry)) {
            self.economy.items[id].view(id)?
        } else {
            json!({"name":item_head(&entry), "details":item_tail(&entry), "location":location})
        };
        Ok(
            json!({"item":item,"stowed":displaced,"equipment_slots":pc.equipment_slots,"spent_bronze":0}),
        )
    }
}

impl Economy {
    fn set_location(&mut self, name: &str, location: Location) {
        if let Some(id) = self.owned_id(name).map(str::to_owned) {
            self.items.get_mut(&id).unwrap().location = location;
        }
    }
}
