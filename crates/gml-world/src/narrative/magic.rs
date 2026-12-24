use super::{
    progression::discipline,
    sheet::{Sheet, SkillType},
    NarrativeState, Power, Result,
};
use serde_json::{json, Value};

struct School {
    en: &'static str,
    ru: &'static str,
    aliases: &'static [&'static str],
    parents: &'static [&'static School],
}

const fn school(
    en: &'static str,
    ru: &'static str,
    aliases: &'static [&'static str],
    parents: &'static [&'static School],
) -> School {
    School {
        en,
        ru,
        aliases,
        parents,
    }
}

const AIR: School = school(
    "air magic",
    "магия воздуха",
    &["wind magic", "магия ветра", "воздух", "air"],
    &[],
);
const EARTH: School = school(
    "earth magic",
    "магия земли",
    &[
        "земляная магия",
        "земные чары",
        "земная магия",
        "земля",
        "earth",
    ],
    &[],
);
const WATER: School = school(
    "water magic",
    "магия воды",
    &["водная магия", "водные чары", "вода", "water"],
    &[],
);
const FIRE: School = school("fire magic", "магия огня", &["огонь", "fire"], &[]);
const SPACE: School = school(
    "space magic",
    "магия пространства",
    &[
        "пространственная магия",
        "spatial magic",
        "пространство",
        "space",
    ],
    &[],
);
const LIGHT: School = school(
    "light magic",
    "магия света",
    &["светлая магия", "световые чары", "свет", "light"],
    &[],
);
const DARK: School = school(
    "darkness magic",
    "магия тьмы",
    &[
        "dark magic",
        "тёмная магия",
        "темная магия",
        "магия мрака",
        "тьма",
        "darkness",
    ],
    &[&AIR, &EARTH, &FIRE, &WATER],
);
const SCHOOLS: &[School] = &[
    AIR,
    EARTH,
    WATER,
    FIRE,
    SPACE,
    LIGHT,
    DARK,
    school(
        "illusion magic",
        "магия иллюзий",
        &["иллюзорная магия", "иллюзии", "illusions"],
        &[&LIGHT, &SPACE],
    ),
    school(
        "healing magic",
        "магия исцеления",
        &[
            "целительная магия",
            "магия лечения",
            "лечебная магия",
            "restoration magic",
        ],
        &[&LIGHT, &WATER],
    ),
    school(
        "solar magic",
        "магия солнца",
        &["солнечная магия", "sun magic"],
        &[&LIGHT, &FIRE],
    ),
    school(
        "crystal magic",
        "магия кристаллов",
        &["кристаллическая магия", "магия кристалла", "crystals"],
        &[&LIGHT, &EARTH],
    ),
    school(
        "refraction magic",
        "магия преломления",
        &["магия преломления света", "преломление света", "refraction"],
        &[&LIGHT, &AIR],
    ),
    school(
        "eclipse magic",
        "магия затмения",
        &["магия затмений", "затмение", "eclipse"],
        &[&LIGHT, &DARK],
    ),
    school(
        "gravity magic",
        "магия гравитации",
        &[
            "гравитационная магия",
            "магия тяготения",
            "гравитация",
            "gravity",
            "gravitational magic",
        ],
        &[&EARTH, &SPACE],
    ),
    school(
        "lightning magic",
        "магия молнии",
        &[
            "магия молний",
            "молния",
            "молнии",
            "электромагия",
            "магия электричества",
            "lightning",
            "electric magic",
        ],
        &[&AIR, &EARTH],
    ),
    school(
        "blood magic",
        "магия крови",
        &[
            "кровавая магия",
            "кровь",
            "гемомантия",
            "hemomancy",
            "blood",
        ],
        &[&WATER, &DARK],
    ),
    school(
        "ice magic",
        "магия льда",
        &[
            "ледяная магия",
            "магия льда и холода",
            "магия холода",
            "frost magic",
            "лёд",
            "лед",
            "ice",
        ],
        &[&WATER, &AIR],
    ),
    school(
        "lava magic",
        "магия лавы",
        &["магия магмы", "magma magic", "лава", "lava"],
        &[&EARTH, &FIRE],
    ),
    school(
        "steam magic",
        "магия пара",
        &["паровая магия", "steam", "пар"],
        &[&FIRE, &WATER],
    ),
    school(
        "plant magic",
        "магия растений",
        &["растительная магия", "flora magic"],
        &[&WATER, &EARTH],
    ),
    school(
        "plasma magic",
        "магия плазмы",
        &["плазменная магия", "плазма", "plasma"],
        &[&AIR, &FIRE],
    ),
];

fn identify(key: &str) -> Option<&'static School> {
    let clean;
    let key = if key.contains("  ") || key.contains(['\n', '\r', '\t', '_', '-']) {
        clean = key
            .replace(['_', '-'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        &clean
    } else {
        key
    };
    let name = discipline(key);
    let name = name
        .strip_prefix("magic of ")
        .or_else(|| name.strip_prefix("magic "))
        .unwrap_or(&name);
    SCHOOLS
        .iter()
        .find(|s| s.en == name || s.ru == name || s.aliases.contains(&name))
}

pub(super) fn is_combined(key: &str) -> bool {
    combined(key).is_some()
}

fn combined(key: &str) -> Option<&'static School> {
    identify(key).filter(|s| !s.parents.is_empty())
}

pub(super) fn school_id(name: &str) -> Option<&'static str> {
    identify(name).map(|s| s.en)
}

fn russian(key: &str) -> bool {
    key.chars().any(|c| matches!(c, 'а'..='я' | 'ё'))
}

fn power_limit(rank: u8) -> Power {
    match rank {
        0 => Power::Minor,
        1..=4 => Power::Simple,
        5..=9 => Power::Standard,
        10..=19 => Power::Major,
        20..=34 => Power::Master,
        35..=49 => Power::Archmage,
        _ => Power::Divine,
    }
}

impl School {
    fn key(&self, sheet: &Sheet, ru: bool) -> String {
        sheet.school_key(if ru { self.ru } else { self.en })
    }
}

impl Sheet {
    pub(super) fn blend(&self, first: &str, rest: &[String]) -> Result<String> {
        if !matches!(rest.len(), 1 | 3) || rest.iter().any(|key| !super::sheet::skill_name(key)) {
            return Err("combine_with needs one or three other schools".into());
        }
        let keys: Vec<_> = std::iter::once(first)
            .chain(rest.iter().map(String::as_str))
            .map(|name| self.skill_key(name))
            .collect();
        let school = SCHOOLS
            .iter()
            .find(|s| {
                s.parents.len() == keys.len()
                    && s.parents
                        .iter()
                        .all(|p| keys.iter().any(|k| school_id(k) == Some(p.en)))
            })
            .ok_or("no combined school for this exact set of different schools")?;
        let key = school.key(self, russian(&keys[0]));
        self.combined_rank(&key, school)?;
        Ok(key)
    }

    fn combined_rank(&self, key: &str, school: &School) -> Result<u8> {
        let mut sum = 0u16;
        let mut weakest = super::progression::MAX_RANK;
        for parent in school.parents {
            let name = parent.key(self, russian(key));
            if self.skills.get(&name).copied().unwrap_or_default() == 0
                || self
                    .skill_types
                    .get(&name)
                    .is_some_and(|kind| !matches!(kind, SkillType::Magical | SkillType::Hybrid))
            {
                return Err(format!("{key} requires training in {name} first"));
            }
            let rank = self.training(&name)?;
            sum += u16::from(rank);
            weakest = weakest.min(rank);
        }
        let own = self.skills.get(key).copied().unwrap_or_default();
        let mean = sum / school.parents.len() as u16;
        let rank = (2 * u16::from(own) + mean + u16::from(weakest)) / 4;
        Ok((rank as u8).min(weakest * 2))
    }

    pub(super) fn training(&self, key: &str) -> Result<u8> {
        let Some(school) = combined(key) else {
            return Ok(self.skills.get(key).copied().unwrap_or_default());
        };
        let rank = self.combined_rank(key, school)?;
        if !self.skills.contains_key(key) {
            let names = school
                .parents
                .iter()
                .map(|p| p.key(self, russian(key)))
                .collect::<Vec<_>>();
            return Err(format!(
                "Discover {key} first by combining {} in one spell using combine_with",
                names.join(" + ")
            ));
        }
        Ok(rank)
    }

    pub(super) fn check_school(
        &self,
        key: &str,
        kind: Option<SkillType>,
        power: Option<Power>,
    ) -> Result<()> {
        if is_combined(key) {
            let rank = self.training(key)?;
            if kind.is_some_and(|kind| kind != SkillType::Magical) {
                return Err(format!("{key} is a magical school"));
            }
            let limit = power_limit(rank);
            if power.is_some_and(|p| p.cost() > limit.cost()) {
                return Err(format!(
                    "{key} effective rank {rank} allows at most {} spell power",
                    json!(limit)
                ));
            }
        }
        Ok(())
    }

    pub(super) fn show_combination(&self, key: &str, row: &mut Value) {
        if let Some(school) = combined(key) {
            let parents: Vec<_> = school
                .parents
                .iter()
                .map(|p| {
                    let name = p.key(self, russian(key));
                    json!({"skill":name, "rank":self.training(&name).unwrap_or_default()})
                })
                .collect();
            row["parents"] = json!(parents);
            let rank = self.training(key).ok();
            row["effective_rank"] = json!(rank);
            row["max_spell_power"] = json!(rank.map(power_limit));
        }
    }

    pub(super) fn prepare_magic(&mut self) {
        for key in self.skills.keys().filter(|k| is_combined(k)) {
            self.skill_types.insert(key.clone(), SkillType::Magical);
        }
    }

    pub(super) fn discover(&mut self, key: &str) -> bool {
        if self.skills.contains_key(key) {
            return false;
        }
        self.skills.insert(key.into(), 0);
        self.skill_types.insert(key.into(), SkillType::Magical);
        true
    }
}

impl NarrativeState {
    pub fn combined_skill(&self, op: &str, args: &Value) -> Result<Option<String>> {
        let Some(with) = args.get("combine_with") else {
            return Ok(None);
        };
        if !matches!(op, "resolve" | "practice" | "use_skill")
            || args.get("actor").is_some_and(|a| a != "player")
            || args.get("technique").is_some()
        {
            return Err("combine_with needs a player skill action; put the schools or spell names in skill and combine_with".into());
        }
        let rest: Vec<String> = serde_json::from_value(with.clone()).map_err(|e| e.to_string())?;
        self.actors["player"]
            .blend(super::text(args, "skill")?, &rest)
            .map(Some)
    }
}
