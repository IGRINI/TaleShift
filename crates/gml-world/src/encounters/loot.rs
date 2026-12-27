use crate::bestiary::{CreatureSize, CreatureTemplate, LootQuality, LootType, MAX_STRENGTH};
use crate::canon::ids::DetRng;
use crate::helpers::{item_head, ITEM_DESC_SEP};
use crate::{SceneItem, World};
use gml_types::ContentLocale;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

mod harvest;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct DefeatLoot {
    species_chance: u8,
    world_chance: u8,
    items: Vec<SceneItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    materials: Vec<Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Remains {
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    lost_materials: BTreeSet<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable_reason: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    claimed: Vec<RecoveredPart>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RecoveredPart {
    item_id: String,
    material: String,
    quantity: u16,
}

impl Remains {
    pub(super) fn is_empty(&self) -> bool {
        self.lost_materials.is_empty()
            && self.unavailable_reason.is_none()
            && self.claimed.is_empty()
    }

    pub(super) fn restore_legacy_claims(&mut self, loot: &DefeatLoot) {
        if self.claimed.is_empty() {
            self.claimed = loot
                .materials
                .iter()
                .filter_map(|item| {
                    Some(RecoveredPart {
                        material: item["spec"]["material"].as_str()?.into(),
                        item_id: item["id"].as_str()?.into(),
                        quantity: item["spec"]["quantity"].as_u64()?.try_into().ok()?,
                    })
                })
                .collect();
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LootProposal {
    items: Option<Vec<DropItem>>,
    lost_materials: BTreeSet<String>,
    unavailable_reason: Option<String>,
    world_drop: Option<WorldDrop>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorldDrop {
    rule: String,
    species_chance_percent: Option<u8>,
    #[serde(default)]
    chance_percent: u8,
    #[serde(default)]
    replaces_species: bool,
    #[serde(default)]
    items: Vec<DropItem>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DropItem {
    name: String,
    details: String,
    quantity: Option<u16>,
    hide: Option<bool>,
    quality: Option<LootQuality>,
    material: Option<String>,
    #[serde(default)]
    wear: crate::economy::Wear,
}

impl DropItem {
    fn part(&self) -> Option<&str> {
        if self.hide == Some(true) {
            Some("hide")
        } else {
            self.material.as_deref()
        }
    }
}

fn validate_items(items: &[DropItem], natural_trophies: bool) -> Result<(), String> {
    if items.len() > 24 {
        return Err(
            "Describe up to 24 different recoverable items, grouping identical pieces".into(),
        );
    }
    let mut names = BTreeSet::new();
    let mut materials = BTreeSet::new();
    let mut has_hide = false;
    for item in items {
        let qty = item.quantity.unwrap_or(1);
        if let Some(code) = &item.material {
            let material = crate::economy::material(code)?;
            if !materials.insert(code)
                || (code == "hide") != (item.hide == Some(true))
                || (matches!(code.as_str(), "magic_core" | "gland") && qty > 1)
                || (material.unit == "piece" && qty > 128)
                || crate::wallet::Wallet::parse(&item.name).is_some()
            {
                return Err("Supply one distinct material lot per part, one hide, gland or core, no currency".into());
            }
        }
        if natural_trophies && item.hide.is_none() {
            return Err(
                "For natural trophies set hide to true for a whole hide or false for other parts"
                    .into(),
            );
        }
        if item.name.trim().is_empty()
            || item.name.chars().count() > 160
            || item.name.contains(ITEM_DESC_SEP)
            || item.name.chars().any(char::is_control)
            || item.details.trim().is_empty()
            || item.details.chars().count() > 1200
            || item.details.contains('\0')
            || qty == 0
            || !names.insert(item.name.trim().to_lowercase())
        {
            return Err(
                "Give every loot item a distinct name, description and positive quantity".into(),
            );
        }
        if item.hide == Some(true) {
            if has_hide || qty != 1 {
                return Err("Only one whole hide can be recovered from an individual".into());
            }
            has_hide = true;
        }
    }
    Ok(())
}

fn drop_percent(chance: u8) -> u8 {
    if chance == 0 {
        0
    } else {
        chance.max(10)
    }
}

fn legacy_quality(strength: u8) -> LootQuality {
    match strength {
        0..=1 => LootQuality::Junk,
        2..=3 => LootQuality::Common,
        4..=5 => LootQuality::Uncommon,
        6..=7 => LootQuality::Rare,
        8 => LootQuality::Epic,
        _ => LootQuality::Legendary,
    }
}

fn species_drop_chance(card: &CreatureTemplate, quality: LootQuality) -> u8 {
    if card.loot_type == Some(LootType::None) {
        return 0;
    }
    (10 + 5 * card.strength.saturating_sub(1) + 7 * quality.rank()).min(100)
}

fn quality_label(quality: LootQuality, locale: ContentLocale) -> &'static str {
    const EN: [&str; 7] = [
        "junk",
        "common",
        "uncommon",
        "rare",
        "epic",
        "legendary",
        "divine",
    ];
    const RU: [&str; 7] = [
        "мусор",
        "обычное",
        "необычное",
        "редкое",
        "эпическое",
        "легендарное",
        "божественное",
    ];
    match locale {
        ContentLocale::English => EN[usize::from(quality.rank())],
        ContentLocale::Russian => RU[usize::from(quality.rank())],
    }
}

fn size_label(size: CreatureSize, locale: ContentLocale) -> &'static str {
    if locale == ContentLocale::English {
        return size.as_str();
    }
    match size {
        CreatureSize::Tiny => "крошечный",
        CreatureSize::Small => "маленький",
        CreatureSize::Medium => "средний",
        CreatureSize::Large => "большой",
        CreatureSize::Huge => "огромный",
        CreatureSize::Gargantuan => "исполинский",
    }
}

impl LootProposal {
    fn chances(&self, card: &CreatureTemplate, quality: LootQuality) -> Result<(u8, u8), String> {
        let items = self.items.as_deref().unwrap_or_default();
        validate_items(items, card.loot_type == Some(LootType::NaturalTrophy))?;
        for code in &self.lost_materials {
            crate::economy::material(code)?;
        }
        for item in items {
            if item
                .part()
                .is_some_and(|code| self.lost_materials.contains(code))
            {
                return Err("Omit destroyed parts from the species trophies".into());
            }
            if let Some(code) = &item.material {
                let m = crate::economy::material(code)?;
                if item.quantity.unwrap_or(1) > super::trophy::limit(code, &m.unit, card.size) {
                    return Err("Trophy exceeds the source size or anatomical limit".into());
                }
            }
        }
        let mut species_chance = species_drop_chance(card, quality);
        let mut world_chance = 0;
        if let Some(drop) = &self.world_drop {
            if drop.rule.trim().is_empty()
                || drop.rule.chars().count() > 2000
                || drop.chance_percent > 100
                || drop
                    .species_chance_percent
                    .is_some_and(|chance| chance > 100)
            {
                return Err(
                    "Cite the applicable world rule and its 0–100 percent drop chance".into(),
                );
            }
            validate_items(&drop.items, false)?;
            if let Some(chance) = drop.species_chance_percent.filter(|_| species_chance > 0) {
                species_chance = drop_percent(chance);
            }
            if drop.replaces_species {
                species_chance = 0;
            }
            world_chance = drop_percent(drop.chance_percent);
        }
        if let Some(reason) = &self.unavailable_reason {
            if reason.trim().is_empty() || reason.chars().count() > 600 || !items.is_empty() {
                return Err("When the fiction leaves nothing recoverable, give the reason and omit species items".into());
            }
            species_chance = 0;
        }
        if self.items.as_ref().is_some_and(Vec::is_empty) {
            species_chance = 0;
        }
        if species_chance != 0 && items.is_empty() && card.loot_type.is_some() {
            return Err(
                "Supply plausible items for this species so its loot chance can be resolved".into(),
            );
        }
        if world_chance != 0 && self.world_drop.as_ref().is_some_and(|d| d.items.is_empty()) {
            return Err("Supply the items granted by the world rule".into());
        }

        Ok((species_chance, world_chance))
    }
}

impl World {
    pub(super) fn loot_rng(&self, purpose: &str, id: &str, species: &str) -> DetRng {
        let seed = self.dice_seed.to_string();
        match self.loot_branch.as_deref() {
            Some(branch) => DetRng::from_parts(&[&seed, branch, purpose, id, species]),
            None => DetRng::from_parts(&[&seed, purpose, id, species]),
        }
    }

    pub fn defeat_creature(&mut self, id: &str, proposal: &Value) -> Result<Value, String> {
        let creature = self
            .creatures
            .get(id)
            .filter(|c| c.place_id == self.encounter_place_id())
            .ok_or("That creature is not in this encounter")?;
        if let Some(result) = creature.loot.as_ref().filter(|_| !creature.active) {
            return Ok(json!({"defeated": id, "loot": result}));
        }
        if !creature.active || !creature.visible {
            return Err("Only a present, revealed enemy can be defeated".into());
        }
        if self.narrative.as_ref().is_some_and(|s| !s.is_taken_out(id)) {
            return Err("A decisive opposed outcome must establish taken_out first".into());
        }
        if creature.loot.is_some() {
            return Ok(self.settle_creature_defeat(id, DefeatLoot::default()));
        }
        let proposal: LootProposal =
            serde_json::from_value(proposal.clone()).map_err(|e| e.to_string())?;
        let card = &creature.template;
        let quality = card
            .loot_quality
            .unwrap_or_else(|| legacy_quality(card.strength));
        let (species_chance, world_chance) = proposal.chances(card, quality)?;
        let mut rng = self.loot_rng("bestiary_loot", id, &card.id);
        let species_hit = rng.range(1, 100) <= usize::from(species_chance);
        let world_hit = rng.range(1, 100) <= usize::from(world_chance);
        let world_items = proposal
            .world_drop
            .iter()
            .filter(|_| world_hit)
            .flat_map(|d| &d.items);
        let world_hides = world_items.clone().any(|item| item.hide == Some(true));
        let drops = proposal
            .items
            .iter()
            .flatten()
            .filter(|item| species_hit && !(world_hides && item.hide == Some(true)))
            .map(|item| (item, quality))
            .chain(world_items.map(|item| (item, item.quality.unwrap_or(quality))))
            .enumerate()
            .map(|(index, (item, grade))| (item, grade, format!("loot_{id}_{}", index + 1)));
        let (items, materials) = self.place_drops(id, drops)?;
        let remains = &mut self.creatures.get_mut(id).unwrap().remains;
        remains.lost_materials = proposal.lost_materials;
        remains.unavailable_reason = proposal.unavailable_reason;
        let result = DefeatLoot {
            materials,
            species_chance,
            world_chance,
            items,
        };
        Ok(self.settle_creature_defeat(id, result))
    }

    fn place_drops<'a>(
        &mut self,
        id: &str,
        drops: impl Iterator<Item = (&'a DropItem, LootQuality, String)>,
    ) -> Result<(Vec<SceneItem>, Vec<Value>), String> {
        let creature = &self.creatures[id];
        let card = &creature.template;
        let mut names: BTreeSet<_> = self
            .creatures
            .values()
            .filter_map(|c| c.loot.as_ref())
            .flat_map(|loot| &loot.items)
            .chain(&self.scene.items)
            .map(|item| item.name.to_lowercase())
            .chain(self.economy.items.values().map(|g| g.name.to_lowercase()))
            .chain(
                self.player_character
                    .equipment
                    .iter()
                    .map(|n| item_head(n).to_lowercase()),
            )
            .chain(
                self.player_character
                    .inventory
                    .iter()
                    .map(|e| item_head(e).to_lowercase()),
            )
            .collect();
        let mut ids: BTreeSet<_> = self.scene.items.iter().map(|i| i.item_id.clone()).collect();
        ids.extend(self.economy.items.keys().cloned());
        ids.extend(
            creature
                .remains
                .claimed
                .iter()
                .map(|part| part.item_id.clone()),
        );
        let mut goods = vec![];
        let mut items = Vec::new();
        let mut claimed = Vec::new();
        let locale = self.world_canon.content_locale;
        for (item, item_quality, base_id) in drops {
            let base = item.name.trim();
            let mut name = base.to_owned();
            for n in 2.. {
                if names.insert(name.to_lowercase()) {
                    break;
                }
                name = format!("{base} ({n})");
            }
            let mut item_id = base_id.clone();
            for n in 2.. {
                if ids.insert(item_id.clone()) {
                    break;
                }
                item_id = format!("{base_id}_{n}");
            }
            let grade = quality_label(item_quality, locale);
            let size = size_label(card.size, locale);
            let amount = item.quantity.unwrap_or(1);
            let details = item.details.trim();
            let strength = card.strength;
            let details = match locale {
                ContentLocale::Russian => format!("{details} Количество: {amount}. Качество: {grade}. Размер существа: {size}, сила: {strength}/{MAX_STRENGTH}."),
                ContentLocale::English => format!("{details} Quantity: {amount}. Quality: {grade}. Creature size: {size}, strength: {strength}/{MAX_STRENGTH}."),
            };
            if let Some(code) = &item.material {
                let source = crate::economy::Source {
                    species_id: card.id.clone(),
                    creature_id: id.into(),
                    size: card.size,
                    part: base.to_owned(),
                };
                let good = crate::economy::Good::trophy(
                    name.clone(),
                    code,
                    u64::from(amount),
                    item_quality,
                    source,
                    item.wear,
                )?;
                goods.push((item_id.clone(), good));
            }
            if let Some(code) = item.part() {
                claimed.push(RecoveredPart {
                    item_id: item_id.clone(),
                    material: code.into(),
                    quantity: amount,
                });
            }
            items.push(SceneItem {
                item_id,
                name,
                location: creature.name.clone(),
                visible: true,
                portable: true,
                owner: String::new(),
                details,
            });
        }
        let materials = goods
            .iter()
            .map(|(id, g)| g.view(id))
            .collect::<Result<Vec<_>, _>>()?;
        self.economy.items.extend(goods);
        self.scene.items.extend(items.iter().cloned());
        self.creatures
            .get_mut(id)
            .unwrap()
            .remains
            .claimed
            .extend(claimed);
        Ok((items, materials))
    }

    fn settle_creature_defeat(&mut self, id: &str, result: DefeatLoot) -> Value {
        let response = json!({"defeated": id, "loot": result});
        let defeated = self
            .creatures
            .get_mut(id)
            .expect("validated encounter creature");
        defeated.active = false;
        defeated.loot = Some(result);
        response
    }
}
