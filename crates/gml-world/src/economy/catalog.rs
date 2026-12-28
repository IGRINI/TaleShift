use super::{GearUse, Grade, NarrativeGear, Spec, Wear};
use crate::bestiary::{CreatureSize, LootQuality};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::LazyLock;

#[derive(Serialize, Deserialize)]
pub struct Material {
    pub code: String,
    pub ru: String,
    pub family: String,
    pub unit: String,
    pub per: u64,
    pub bronze: u64,
    pub strength: u8,
    pub capacity: u8,
    pub special: bool,
}

pub static MATERIALS: LazyLock<Vec<Material>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("materials.json")).expect("material catalog")
});

pub fn material(code: &str) -> Result<&'static Material, String> {
    MATERIALS
        .iter()
        .find(|m| m.code == code)
        .ok_or_else(|| format!("Unknown material {code}. Use economy catalog."))
}

#[derive(Serialize)]
pub struct Recipe {
    pub code: &'static str,
    pub families: &'static [&'static str],
    pub units: u64,
    pub fittings: u64,
    pub labor: u64,
    pub slot: &'static str,
    pub skills: &'static [&'static str],
    pub uses: &'static [GearUse],
}

const fn recipe(
    code: &'static str,
    families: &'static [&'static str],
    units: u64,
    fittings: u64,
    labor: u64,
    slot: &'static str,
    uses: &'static [GearUse],
) -> Recipe {
    Recipe {
        code,
        families,
        units,
        fittings,
        labor,
        slot,
        skills: match uses {
            [primary, ..] => primary.skills(),
            [] => &[],
        },
        uses,
    }
}

use GearUse::*;
const SWORDS: &[GearUse] = &[Sword, Melee, Parry];
const PLATES: &[&str] = &["metal", "plate", "stone", "bone"];
pub const RECIPES: &[Recipe] = &[
    recipe(
        "short_sword",
        &["metal", "bone"],
        700,
        5,
        20,
        "hand",
        SWORDS,
    ),
    recipe("sword", &["metal", "bone"], 1200, 12, 40, "hand", SWORDS),
    recipe(
        "greatsword",
        &["metal", "bone"],
        2200,
        18,
        60,
        "both_hands",
        SWORDS,
    ),
    recipe("training_sword", &["wood"], 500, 1, 1, "hand", SWORDS),
    recipe(
        "knife",
        &["metal", "stone", "bone"],
        200,
        2,
        6,
        "hand",
        &[Knife, Melee, Parry, Skinning],
    ),
    recipe(
        "axe",
        &["metal", "stone", "bone"],
        900,
        6,
        14,
        "hand",
        &[Axe, Melee, Parry, Woodcutting],
    ),
    recipe(
        "hammer",
        &["metal", "stone"],
        1300,
        6,
        15,
        "hand",
        &[Hammer, Melee, Parry, Demolition],
    ),
    recipe(
        "spear",
        &["metal", "stone", "bone"],
        350,
        8,
        7,
        "hand",
        &[Spear, Melee, Parry],
    ),
    recipe("bow", &["wood", "bone"], 900, 4, 28, "both_hands", &[Bow]),
    recipe("arrow", &["wood"], 25, 1, 0, "", &[]),
    recipe("bolt", &["wood"], 35, 1, 0, "", &[]),
    recipe("sling_bullet", &["metal", "stone"], 30, 0, 0, "", &[]),
    recipe(
        "staff",
        &["wood", "bone"],
        1200,
        4,
        12,
        "hand",
        &[Staff, Melee, Parry, Magic],
    ),
    recipe(
        "shield",
        &["wood", "metal", "plate", "bone"],
        2400,
        12,
        28,
        "shield",
        &[Shield, Block],
    ),
    recipe("cuirass", PLATES, 6500, 28, 95, "body", &[Armor]),
    recipe("helmet", PLATES, 1400, 7, 26, "head", &[Armor]),
    recipe("leggings", &["cloth"], 9500, 6, 18, "legs", &[]),
    recipe("greaves", PLATES, 2400, 12, 36, "legs", &[Armor]),
    recipe("gloves", &["cloth"], 1800, 2, 9, "gloves", &[]),
    recipe("gauntlets", PLATES, 800, 6, 24, "gloves", &[Armor]),
    recipe("leather_armor", &["cloth"], 16000, 20, 45, "body", &[Armor]),
    recipe("cloak", &["cloth"], 18000, 3, 14, "back", &[Stealth]),
    recipe("boots", &["cloth"], 4500, 4, 12, "feet", &[Hiking]),
    recipe(
        "pickaxe",
        &["metal", "stone"],
        1700,
        5,
        18,
        "hand",
        &[Mining],
    ),
    recipe("smith_hammer", &["metal"], 1100, 4, 15, "hand", &[Smithing]),
    recipe("ring", &["metal", "bone", "gem"], 5, 1, 15, "ring", &[]),
    recipe(
        "amulet",
        &["metal", "bone", "gem", "arcane", "part"],
        12,
        4,
        15,
        "neck",
        &[],
    ),
    recipe("token", &["wood", "stone", "bone"], 20, 0, 1, "", &[]),
    recipe("satchel", &["cloth"], 8000, 4, 8, "", &[]),
    recipe("tunic", &["fiber"], 400, 2, 7, "shirt", &[]),
    recipe("cord", &["fiber"], 20, 0, 1, "", &[]),
    recipe("paper_scrap", &["cloth"], 25, 0, 0, "", &[]),
    recipe("candle", &["organic"], 60, 0, 1, "", &[]),
    recipe("flask", &["metal", "stone"], 200, 2, 4, "", &[]),
];

#[derive(Serialize, Debug)]
pub struct Charm {
    pub code: &'static str,
    pub load: u8,
    pub effect: &'static str,
    pub ru: &'static str,
    pub ability: Option<&'static str>,
}
pub const CHARMS: &[Charm] = &[
    Charm {
        code: "light",
        load: 1,
        effect: "Light as a torch on command",
        ru: "Свет факела по команде",
        ability: None,
    },
    Charm {
        code: "warmth",
        load: 2,
        effect: "Protection from ordinary cold",
        ru: "Защита от обычного мороза",
        ability: None,
    },
    Charm {
        code: "might",
        load: 4,
        effect: "+1 Strength checks",
        ru: "+1 к проверкам силы",
        ability: Some("str"),
    },
    Charm {
        code: "grace",
        load: 4,
        effect: "+1 Dexterity checks",
        ru: "+1 к проверкам ловкости",
        ability: Some("dex"),
    },
    Charm {
        code: "ward",
        load: 4,
        effect: "+1 Constitution checks",
        ru: "+1 к проверкам телосложения",
        ability: Some("con"),
    },
    Charm {
        code: "insight",
        load: 4,
        effect: "+1 Wisdom checks",
        ru: "+1 к проверкам мудрости",
        ability: Some("wis"),
    },
    Charm {
        code: "clarity",
        load: 4,
        effect: "+1 Intelligence checks",
        ru: "+1 к проверкам интеллекта",
        ability: Some("int"),
    },
    Charm {
        code: "voice",
        load: 4,
        effect: "+1 Charisma checks",
        ru: "+1 к проверкам харизмы",
        ability: Some("cha"),
    },
    Charm {
        code: "gills",
        load: 5,
        effect: "Breathe underwater",
        ru: "Дыхание под водой",
        ability: None,
    },
];

pub fn catalog(filter: &str) -> Value {
    let f = filter.to_lowercase();
    let rows: Vec<_> = MATERIALS
        .iter()
        .filter(|m| {
            f.is_empty() || m.family == f || m.code.contains(&f) || m.ru.to_lowercase().contains(&f)
        })
        .collect();
    json!({"materials":rows,"recipes":RECIPES,"enchantments":CHARMS,
        "narrative":super::checks::rules()})
}

pub fn find_recipe(kind: &str) -> Result<&'static Recipe, String> {
    RECIPES
        .iter()
        .find(|r| r.code == kind)
        .ok_or_else(|| format!("Unknown recipe {kind}"))
}

pub fn hide_area(size: CreatureSize) -> u64 {
    match size {
        CreatureSize::Tiny => 300,
        CreatureSize::Small => 3000,
        CreatureSize::Medium => 10000,
        CreatureSize::Large => 25000,
        CreatureSize::Huge => 60000,
        CreatureSize::Gargantuan => 120000,
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Estimate {
    pub material_bronze: u64,
    pub fittings_bronze: u64,
    pub labor_bronze: u64,
    pub magic_bronze: u64,
    pub buy_bronze: u64,
    pub sell_bronze: u64,
    pub input_units: u64,
    pub unit: String,
    pub strength: u8,
    pub capacity: u8,
    pub load: u8,
    pub skill_edge: i16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narrative: Option<NarrativeGear>,
    pub effects: Vec<&'static Charm>,
}

impl Spec {
    pub fn quote(
        &self,
        quality: LootQuality,
        size: Option<CreatureSize>,
        basis: Option<u64>,
    ) -> Result<Estimate, String> {
        let m = material(&self.material)?;
        let count = self.quantity;
        if !(1..=1_000_000).contains(&count) || self.enchantments.len() > CHARMS.len() {
            return Err("Invalid amount or too many enchantments".into());
        }
        let master = self.grade == Grade::Master;
        let (units, fittings, labor, slot, uses) = if self.kind == "raw" {
            if master || !self.enchantments.is_empty() {
                return Err("Raw materials cannot be masterwork or enchanted".into());
            }
            (count, 0, 0, "", &[] as &[GearUse])
        } else {
            let r = find_recipe(&self.kind)?;
            let supported = match self.kind.as_str() {
                "paper_scrap" => m.code == "paper",
                "leather_armor" => matches!(m.code.as_str(), "leather" | "rawhide"),
                "candle" => matches!(m.code.as_str(), "wax" | "fat"),
                "tunic" | "cord" => m.unit == "g",
                "flask" if m.family == "stone" => matches!(m.code.as_str(), "ceramic" | "glass"),
                _ if m.family == "cloth" => matches!(
                    m.code.as_str(),
                    "leather" | "rawhide" | "felt" | "fur" | "membrane"
                ),
                _ => true,
            };
            if !r.families.contains(&m.family.as_str()) || !supported {
                return Err("Material is incompatible with recipe".into());
            }
            if !r.slot.is_empty() && count != 1 {
                return Err("Create one equippable item per lot".into());
            }
            let units = if m.unit == "piece" || m.unit == "dose" {
                match self.kind.as_str() {
                    "cuirass" => {
                        if m.code == "scale" {
                            80
                        } else {
                            8
                        }
                    }
                    "helmet" | "shield" => {
                        if m.code == "scale" {
                            24
                        } else {
                            3
                        }
                    }
                    _ => 1,
                }
            } else {
                r.units
            };
            (
                units * count,
                r.fittings * count,
                r.labor * count * if master { 2 } else { 1 },
                r.slot,
                r.uses,
            )
        };
        let mut effects = vec![];
        let capacity = if slot.is_empty() {
            0
        } else {
            m.capacity + u8::from(master)
        };
        let mut load = 0;
        for code in &self.enchantments {
            let charm = CHARMS
                .iter()
                .find(|e| e.code == code)
                .ok_or("Unknown enchantment")?;
            if effects.iter().any(|e: &&Charm| e.code == code) {
                return Err("Duplicate enchantment".into());
            }
            load += charm.load;
            effects.push(charm);
        }
        if load > capacity {
            return Err(format!(
                "Enchantment load {load} exceeds capacity {capacity}"
            ));
        }
        let magic = 40 * u64::from(load).pow(2);
        let rarity = [1u64, 2, 3, 6, 12, 24, 48][quality.rank() as usize];
        let scale = if m.code == "hide" {
            hide_area(size.unwrap_or(CreatureSize::Medium))
        } else {
            10000
        };
        let raw =
            (u128::from(m.bronze) * u128::from(units) * u128::from(rarity) * u128::from(scale))
                .div_ceil(u128::from(m.per) * 20000);
        let material = basis.unwrap_or(raw as u64);
        let total = material
            .checked_add(fittings + labor + magic)
            .ok_or("Price overflow")?;
        let fraction = match self.wear {
            Wear::New => 100,
            Wear::Worn => 75,
            Wear::Damaged => 40,
        };
        let buy = total
            .checked_mul(fraction)
            .ok_or("Price overflow")?
            .div_ceil(100)
            .max(1);
        let strength = m.strength + u8::from(master);
        let edge = if slot.is_empty() {
            0
        } else if self.wear == Wear::Damaged {
            -1
        } else if master || strength >= 5 {
            1
        } else {
            0
        };
        Ok(Estimate {
            material_bronze: material,
            fittings_bronze: fittings,
            labor_bronze: labor,
            magic_bronze: magic,
            buy_bronze: buy,
            sell_bronze: buy / 2,
            input_units: units,
            unit: m.unit.clone(),
            strength,
            capacity,
            load,
            skill_edge: edge,
            narrative: (!slot.is_empty()).then(|| {
                NarrativeGear::new(
                    uses,
                    self.wear,
                    edge,
                    effects.iter().any(|e| e.ability.is_some()),
                )
            }),
            effects,
        })
    }
}
