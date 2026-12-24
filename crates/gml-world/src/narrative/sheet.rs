use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{Fact, Result};

pub const ABILITIES: [&str; 6] = ["str", "dex", "con", "int", "wis", "cha"];

pub(super) fn token(value: &str) -> bool {
    !value.trim().is_empty() && value.chars().count() <= 180 && !value.chars().any(char::is_control)
}

pub(super) fn skill_name(value: &str) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= 180
        && !value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

pub(super) fn prose(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 2400
}

pub(super) fn normalized(value: &str) -> String {
    value.trim().to_lowercase()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Technique {
    pub name: String,
    pub school: String,
    pub effect: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spell_power: Option<super::Power>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exertion: Option<super::Power>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unique: bool,
    #[serde(default)]
    pub aliases: BTreeSet<String>,
}

impl Technique {
    pub(super) fn validate(&self) -> Result<()> {
        let names: BTreeSet<_> = std::iter::once(&self.name)
            .chain(&self.aliases)
            .map(|name| normalized(name))
            .collect();
        if (self.spell_power.is_some() || self.exertion.is_some()) && !self.unique
            || !token(&self.name)
            || !token(&self.school)
            || !prose(&self.effect)
            || self.aliases.len() > 32
            || self.aliases.iter().any(|a| !token(a))
            || names.len() != self.aliases.len() + 1
        {
            return Err("invalid technique: name, school and effect are required".into());
        }
        Ok(())
    }

    pub(super) fn has_name(&self, name: &str) -> bool {
        normalized(&self.name) == normalized(name)
            || self
                .aliases
                .iter()
                .any(|alias| normalized(alias) == normalized(name))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SkillType {
    Physical,
    Magical,
    Hybrid,
    Intellectual,
    Social,
}

impl SkillType {
    pub(super) fn target(self) -> &'static str {
        match self {
            Self::Physical => "type:physical",
            Self::Hybrid => "type:hybrid",
            Self::Magical => "type:magical",
            Self::Intellectual => "type:intellectual",
            Self::Social => "type:social",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Sheet {
    pub name: String,
    #[serde(default)]
    pub abilities: BTreeMap<String, u8>,
    #[serde(default)]
    pub skills: BTreeMap<String, u8>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skill_types: BTreeMap<String, SkillType>,
    #[serde(default)]
    pub specialties: BTreeMap<String, String>,
    #[serde(default)]
    pub techniques: Vec<Technique>,
}

impl Sheet {
    pub(super) fn read(value: &Value) -> Result<Self> {
        crate::equipment::read_slots(value.get("equipment_slots"))?;
        if let Some(wallet) = value.get("wallet") {
            serde_json::from_value::<crate::wallet::Wallet>(wallet.clone())
                .map_err(|e| format!("Invalid wallet: {e}"))?;
        }
        if value
            .get("ruleset_id")
            .is_some_and(|id| id != "narrative_v1")
            || [
                "aspects",
                "stunts",
                "refresh",
                "points",
                "spell_slots",
                "spell_slots_max",
                "mana",
                "hp",
                "ac",
                "level",
                "class_role",
                "saving_throws",
                "concentration",
                "spells",
                "features",
                "speed",
                "senses",
                "languages",
                "passive_perception",
            ]
            .iter()
            .any(|key| value.get(key).is_some())
        {
            return Err("incompatible narrative character fields".into());
        }
        let mut sheet: Self = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        if !token(&sheet.name) {
            return Err("character name required".into());
        }
        sheet.abilities = ratings(sheet.abilities, true)?;
        sheet.skills = ratings(sheet.skills, false)?;
        for (name, kind) in std::mem::take(&mut sheet.skill_types) {
            let key = normalized(&name);
            if !sheet.skills.contains_key(&key) || sheet.skill_types.insert(key, kind).is_some() {
                return Err("skill_types must reference distinct skills on this sheet".into());
            }
        }
        for key in ABILITIES {
            sheet.abilities.entry(key.to_string()).or_insert(10);
        }
        if sheet
            .specialties
            .iter()
            .any(|(s, t)| !sheet.skills.contains_key(s) || !token(t))
        {
            return Err("invalid specialty".into());
        }
        let mut known = BTreeSet::new();
        for technique in &sheet.techniques {
            technique.validate()?;
            for name in std::iter::once(&technique.name).chain(&technique.aliases) {
                if !known.insert(normalized(name)) {
                    return Err("duplicate technique name".into());
                }
            }
        }
        Ok(sheet)
    }

    pub(super) fn learn(&mut self, mut new: Technique) -> Result<()> {
        new.validate()?;
        new.school = self.skill_key(&new.school);
        self.check_school(&new.school, None, new.spell_power)?;
        if std::iter::once(&new.name).chain(&new.aliases).any(|name| {
            let key = self.school_key(name);
            self.skills.contains_key(&key) || key == new.school || super::magic::is_combined(&key)
        }) {
            return Err("a technique needs a distinct name from the skill".into());
        }
        let existing = self.techniques.iter().position(|t| {
            normalized(&t.effect) == normalized(&new.effect)
                && self.school_key(&t.school) == new.school
        });
        for (index, t) in self.techniques.iter().enumerate() {
            if Some(index) != existing
                && std::iter::once(&new.name)
                    .chain(&new.aliases)
                    .any(|n| t.has_name(n))
            {
                return Err("technique name already refers to another effect".into());
            }
        }
        if let Some(index) = existing {
            let mut current = self.techniques[index].clone();
            if new.spell_power.is_some() && current.spell_power != new.spell_power
                || new.exertion.is_some() && current.exertion != new.exertion
            {
                return Err("a technique alias cannot change its resource cost".into());
            }
            current.unique |= new.unique;
            new.aliases.insert(new.name);
            for alias in new.aliases {
                if !current.has_name(&alias) {
                    current.aliases.insert(alias);
                }
            }
            current.validate()?;
            self.techniques[index] = current;
        } else {
            if self.techniques.len() >= 128 {
                return Err("technique limit reached".into());
            }
            new.aliases
                .retain(|a| normalized(a) != normalized(&new.name));
            self.skills.entry(new.school.clone()).or_default();
            self.techniques.push(new);
        }
        Ok(())
    }
}

fn ratings(input: BTreeMap<String, u8>, abilities: bool) -> Result<BTreeMap<String, u8>> {
    let mut out = BTreeMap::new();
    for (name, value) in input {
        let name = normalized(&name);
        let field = if abilities { "abilities" } else { "skills" };
        if abilities && !ABILITIES.contains(&name.as_str()) {
            return Err(format!(
                "Unknown ability {name:?}. Use str, dex, con, int, wis or cha."
            ));
        }
        if !abilities && !skill_name(&name) {
            return Err(format!("Invalid skill name {name:?}."));
        }
        let range = if abilities {
            1..=30
        } else {
            0..=super::progression::MAX_RANK
        };
        if !range.contains(&value) {
            return Err(format!(
                "{field}.{name} = {value}. Expected {}–{}.",
                range.start(),
                range.end()
            ));
        }
        if out.contains_key(&name) {
            return Err(format!("Duplicate rating {field}.{name}."));
        }
        out.insert(name, value);
    }
    Ok(out)
}

pub(super) fn sheet_facts(sheet: &Value, id: &str) -> Result<Vec<Fact>> {
    let Some(rows) = sheet.get("facts") else {
        return Ok(Vec::new());
    };
    let mut keys = BTreeSet::new();
    rows.as_array()
        .ok_or("facts must be an array")?
        .iter()
        .map(|value| {
            let mut value = value.clone();
            let fields = value
                .as_object_mut()
                .ok_or("expected fact with key and text")?;
            fields.insert("subject".into(), json!(id));
            fields.entry("readers").or_insert_with(|| json!([id]));
            fields.entry("portable").or_insert_with(|| json!(true));
            let fact: Fact = serde_json::from_value(value).map_err(|e| e.to_string())?;
            fact.validate()?;
            if !keys.insert(fact.key.clone()) {
                return Err(format!("Duplicate character fact key {:?}.", fact.key));
            }
            Ok(fact)
        })
        .collect()
}

pub fn validate_sheet(sheet: &Value) -> Result<()> {
    let hero = Sheet::read(sheet)?;
    for key in hero.skills.keys() {
        hero.check_school(key, hero.skill_types.get(key).copied(), None)?;
    }
    for technique in &hero.techniques {
        hero.check_school(
            &hero.school_key(&technique.school),
            None,
            technique.spell_power,
        )?;
    }
    sheet_facts(sheet, "player")?;
    Ok(())
}
