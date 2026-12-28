use super::{Economy, Location, Wear, RECIPES};
use serde::Serialize;
use serde_json::{json, Value};
use std::{cmp::Reverse, collections::BTreeMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GearRole {
    Action,
    Opposition,
    Defense,
}

#[derive(Clone, Copy, Debug)]
pub struct GearCheck<'a> {
    pub ability: &'a str,
    pub skill: Option<&'a str>,
    pub skill_type: Option<&'a str>,
    pub role: GearRole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GearGroup {
    Item,
    Armor,
    Enchantment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GearUse {
    Sword,
    Knife,
    Axe,
    Hammer,
    Spear,
    Bow,
    Staff,
    Melee,
    Parry,
    Magic,
    Shield,
    Block,
    Armor,
    Skinning,
    Woodcutting,
    Demolition,
    Stealth,
    Hiking,
    Mining,
    Smithing,
}

const MAGIC_TYPES: &[&str] = &["magical", "hybrid"];
const PHYSICAL_TYPES: &[&str] = &["physical", "hybrid"];
const DEFENSE_ABILITIES: &[&str] = &["str", "dex", "con"];
const DEFENSE_SKILLS: &[&str] = &[
    "defense",
    "defence",
    "dodge",
    "evasion",
    "защита",
    "оборона",
    "уклонение",
];
const DEFENSE_USES: &[GearUse] = {
    use GearUse::*;
    &[
        Armor, Shield, Block, Parry, Melee, Sword, Knife, Axe, Hammer, Spear, Staff,
    ]
};

pub(super) fn rules() -> Value {
    let additional_skills: BTreeMap<_, _> = RECIPES
        .iter()
        .flat_map(|recipe| recipe.uses.iter().skip(1))
        .filter(|usage| !usage.skills().is_empty())
        .map(|usage| (usage, usage.skills()))
        .collect();
    json!({
        "equipment_only":true,
        "one_per_group":[GearGroup::Item, GearGroup::Armor, GearGroup::Enchantment],
        "additional_skills":additional_skills,
        "magic_skill_types":MAGIC_TYPES,
        "physical_skill_types":PHYSICAL_TYPES,
        "armor":{"abilities":DEFENSE_ABILITIES, "physical_defense":true,
            "opposition_skills":DEFENSE_SKILLS, "opposition_uses":DEFENSE_USES}
    })
}

impl GearUse {
    pub(super) const fn skills(self) -> &'static [&'static str] {
        match self {
            Self::Sword => &[
                "fencing",
                "swordsmanship",
                "sword",
                "swords",
                "sword fighting",
                "blades",
                "фехтование",
                "владение мечом",
                "бой мечом",
                "меч",
                "мечи",
                "клинки",
            ],
            Self::Knife => &[
                "knives",
                "knife",
                "knife fighting",
                "daggers",
                "dagger",
                "ножевой бой",
                "владение ножом",
                "бой на ножах",
                "ножи",
                "кинжалы",
                "бой кинжалом",
            ],
            Self::Axe => &[
                "axes",
                "axe",
                "axe fighting",
                "владение топором",
                "топоры",
                "топор",
                "бой топором",
            ],
            Self::Hammer => &[
                "hammers",
                "hammer",
                "warhammer",
                "blunt weapons",
                "дробящее оружие",
                "молоты",
                "владение молотом",
                "бой молотом",
            ],
            Self::Spear => &[
                "spears",
                "spear",
                "polearms",
                "spear fighting",
                "spear throwing",
                "владение копьём",
                "владение копьем",
                "копья",
                "древковое оружие",
                "бой копьём",
                "бой копьем",
                "метание копья",
            ],
            Self::Bow => &[
                "archery",
                "bows",
                "bow",
                "shooting",
                "marksmanship",
                "ranged combat",
                "стрельба из лука",
                "стрельба",
                "луки",
                "владение луком",
                "дальний бой",
            ],
            Self::Staff => &[
                "staves",
                "staff",
                "staff fighting",
                "quarterstaff",
                "бой посохом",
                "посохи",
                "владение посохом",
            ],
            Self::Melee => &[
                "melee",
                "melee combat",
                "melee weapons",
                "close combat",
                "ближний бой",
                "оружие ближнего боя",
                "холодное оружие",
            ],
            Self::Parry => &["parry", "parrying", "парирование"],
            Self::Magic => &[],
            Self::Shield => &[
                "shield",
                "shields",
                "shield bash",
                "shield block",
                "щит",
                "щиты",
                "владение щитом",
                "удар щитом",
                "блок щитом",
                "защита щитом",
            ],
            Self::Block => &[
                "block",
                "blocking",
                "guard",
                "блок",
                "блокирование",
                "прикрытие",
            ],
            Self::Armor => &["armor", "armour", "доспехи", "броня"],
            Self::Skinning => &[
                "skinning",
                "field dressing",
                "butchery",
                "снятие шкур",
                "разделка",
                "разделка туш",
            ],
            Self::Woodcutting => &[
                "woodcutting",
                "logging",
                "лесозаготовка",
                "рубка дров",
                "рубка деревьев",
            ],
            Self::Demolition => &[
                "demolition",
                "breaking barriers",
                "снос",
                "разрушение преград",
            ],
            Self::Stealth => &[
                "stealth",
                "sneaking",
                "concealment",
                "скрытность",
                "маскировка",
            ],
            Self::Hiking => &[
                "hiking",
                "marching",
                "trekking",
                "пешие переходы",
                "марш бросок",
                "ходьба",
            ],
            Self::Mining => &[
                "mining",
                "quarrying",
                "горное дело",
                "добыча руды",
                "добыча камня",
            ],
            Self::Smithing => &[
                "smithing",
                "blacksmithing",
                "forging",
                "кузнечное дело",
                "ковка",
            ],
        }
    }

    fn applies(self, check: GearCheck<'_>) -> bool {
        let skill = check.skill.unwrap_or_default();
        let category = check
            .skill_type
            .map(|tag| tag.strip_prefix("type:").unwrap_or(tag));
        if self == Self::Magic {
            return !skill.is_empty() && category.is_some_and(|kind| MAGIC_TYPES.contains(&kind));
        }
        if category.is_some_and(|kind| !PHYSICAL_TYPES.contains(&kind)) {
            return false;
        }
        if self == Self::Armor {
            return DEFENSE_ABILITIES.contains(&check.ability)
                && match check.role {
                    GearRole::Action => false,
                    GearRole::Defense => true,
                    GearRole::Opposition => {
                        DEFENSE_SKILLS.contains(&skill)
                            || DEFENSE_USES
                                .iter()
                                .any(|usage| usage.skills().contains(&skill))
                    }
                };
        }
        if self == Self::Block && skill.is_empty() {
            return check.role == GearRole::Defense && DEFENSE_ABILITIES.contains(&check.ability);
        }
        self.skills().contains(&skill)
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct NarrativeGear {
    pub uses: &'static [GearUse],
    pub group: Option<GearGroup>,
    pub edge: i16,
    pub enchantment_edge: i16,
}

impl NarrativeGear {
    pub(super) fn new(
        uses: &'static [GearUse],
        wear: Wear,
        skill_edge: i16,
        enchanted: bool,
    ) -> Self {
        let group = match uses {
            [] => None,
            [GearUse::Armor] => Some(GearGroup::Armor),
            _ => Some(GearGroup::Item),
        };
        let edge = if group.is_none() {
            0
        } else if wear == Wear::New {
            1
        } else {
            skill_edge
        };
        Self {
            uses,
            group,
            edge,
            enchantment_edge: i16::from(enchanted),
        }
    }
}

impl Economy {
    pub fn check_bonuses(&self, check: GearCheck<'_>) -> Vec<(String, String, i16)> {
        if self.items.is_empty() {
            return Vec::new();
        }
        let skill = check.skill.map(|key| {
            key.to_lowercase()
                .replace(['_', '-'], " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        });
        let check = GearCheck {
            skill: skill.as_deref(),
            ..check
        };
        let mut best = BTreeMap::new();
        for (id, good) in self
            .items
            .iter()
            .filter(|(_, g)| g.location == Location::Equipment)
        {
            let Ok(estimate) = good.estimate() else {
                continue;
            };
            let Some(gear) = estimate.narrative else {
                continue;
            };
            let mut offer = |group, edge| {
                let candidate = (edge, estimate.strength, Reverse((&good.name, id)));
                let winner = best.entry(group).or_insert(candidate);
                *winner = candidate.max(*winner);
            };
            if let Some(group) = gear.group {
                if gear.uses.iter().any(|usage| usage.applies(check)) {
                    offer(group, gear.edge);
                }
            }
            if estimate
                .effects
                .iter()
                .any(|effect| effect.ability == Some(check.ability))
            {
                offer(GearGroup::Enchantment, gear.enchantment_edge);
            }
        }
        let mut by_item = BTreeMap::new();
        for (edge, _, Reverse(item)) in best.into_values() {
            *by_item.entry(item).or_insert(0) += edge;
        }
        by_item
            .into_iter()
            .filter(|(_, edge)| *edge != 0)
            .map(|((name, id), edge)| (id.clone(), format!("{name} ({edge:+})"), edge))
            .collect()
    }
}
