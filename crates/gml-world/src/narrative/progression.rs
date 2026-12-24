use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    sheet::{normalized, prose, skill_name, token, Sheet},
    NarrativeState, Result,
};
use crate::World;

const PRACTICES_PER_LEVEL: usize = 3;
const XP_PER_PRACTICE: u32 = 10;
const XP_PER_LEVEL: u32 = XP_PER_PRACTICE * PRACTICES_PER_LEVEL as u32;
pub(super) const MAX_RANK: u8 = 70;
const STAGES: [&str; 7] = [
    "basic", "standard", "advanced", "expert", "master", "archmage", "divine",
];

fn stage(rank: u8) -> usize {
    usize::from(rank / 10).min(STAGES.len() - 1)
}

pub(super) fn stage_name(rank: u8) -> &'static str {
    STAGES[stage(rank)]
}

fn threshold(rank: u8) -> u32 {
    XP_PER_LEVEL * 3u32.pow(stage(rank) as u32)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Practice {
    #[serde(default, skip_serializing)]
    turns: BTreeSet<u64>,
    #[serde(default)]
    xp_tenths: u64,
    #[serde(default)]
    last_turn: Option<u64>,
    #[serde(default)]
    training_minutes_this_turn: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_gain: Option<Gain>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Gain {
    turn: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    day: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time: Option<String>,
    previous_rank: u8,
    rank: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Training {
    actor: Option<String>,
    skill: String,
    focus: String,
    training_minutes: NonZeroU32,
    #[serde(default)]
    with_teacher: bool,
    reason: String,
}

#[derive(Clone, Copy)]
pub(super) struct Activity {
    pub minutes: Option<NonZeroU32>,
    pub with_teacher: bool,
    pub challenge: bool,
    pub spent: u64,
}

pub(super) fn discipline(key: &str) -> Cow<'_, str> {
    let key = key
        .strip_suffix(" · мастерство")
        .or_else(|| key.strip_suffix(" · mastery"))
        .unwrap_or(key);
    let base = [
        "основы ",
        "basics of ",
        "advanced ",
        "expert ",
        "master ",
        "archmage ",
        "divine ",
    ]
    .iter()
    .find_map(|prefix| key.strip_prefix(prefix))
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .unwrap_or(key);
    let base = base
        .strip_prefix("стихийная ")
        .or_else(|| base.strip_prefix("продвинутая "))
        .filter(|s| s.starts_with("магия "))
        .unwrap_or(base);
    if let Some(school) = base.strip_prefix("магии ") {
        return format!("магия {school}").into();
    }
    Cow::Borrowed(match base {
        "огненные чары" | "огненная магия" => "магия огня",
        "воздушные чары" | "воздушная магия" => "магия воздуха",
        "фехтования" | "продвинутое фехтование" => "фехтование",
        "fire charms" => "fire magic",
        "air charms" => "air magic",
        _ => base,
    })
}

impl Sheet {
    pub(super) fn school_key(&self, name: &str) -> String {
        let name = normalized(name);
        if self.skills.contains_key(&name) {
            return name;
        }
        let base = discipline(&name);
        let id = super::magic::school_id(&name);
        self.skills
            .keys()
            .find(|key| {
                discipline(key) == base || id.is_some() && super::magic::school_id(key) == id
            })
            .cloned()
            .unwrap_or_else(|| base.into_owned())
    }

    pub(super) fn skill_key(&self, name: &str) -> String {
        let key = self.school_key(name);
        if self.skills.contains_key(&key) || super::magic::is_combined(&key) {
            return key;
        }
        if let Some(t) = self.techniques.iter().find(|t| t.has_name(name)) {
            return self.school_key(&t.school);
        }
        self.specialties
            .iter()
            .find(|(_, title)| normalized(title) == normalized(name))
            .map(|(key, _)| key.clone())
            .unwrap_or(key)
    }
}

impl NarrativeState {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn prepare_schools(&mut self) {
        let hero = self.actors.get_mut("player").unwrap();
        for i in 0..hero.techniques.len() {
            let key = hero.school_key(&hero.techniques[i].school);
            hero.techniques[i].school.clone_from(&key);
            hero.skills.entry(key).or_default();
        }
        hero.prepare_magic();
    }

    pub(super) fn restore_legacy_gains(&mut self) {
        for practice in self.practice.values_mut() {
            if let Some(&turn) = practice.turns.last() {
                practice.last_turn = Some(turn);
                practice.xp_tenths = practice.turns.len() as u64 * u64::from(XP_PER_PRACTICE) * 10;
                practice.turns.clear();
            }
        }
        let hero = self.actors.get_mut("player").unwrap();
        for (id, receipt) in &self.receipts {
            let Some(turn) = id
                .strip_prefix("gm:")
                .and_then(|s| s.split_once(':'))
                .and_then(|(turn, _)| turn.parse::<u64>().ok())
            else {
                continue;
            };
            let result = &receipt.result;
            let (key, rank) = match receipt.op.as_str() {
                "evolve" => {
                    let Some(key) = result["skill"].as_str() else {
                        continue;
                    };
                    let Some(&rank) = hero.skills.get(key) else {
                        continue;
                    };
                    if rank == 0 || result["rank"] != rank {
                        continue;
                    }
                    (key.to_owned(), rank)
                }
                "record_fact" => {
                    let Some(f) = result["id"].as_str().and_then(|id| self.facts.get_mut(id))
                    else {
                        continue;
                    };
                    if f.subject != "player"
                        || !f.visible("player")
                        || f.portable != Some(true)
                        || !f.key.ends_with("_foundations")
                        || !f.recovery.is_empty()
                        || f.edge != 1
                        || f.applies_to.len() != 1
                        || result["fact"] != json!(f)
                    {
                        continue;
                    }
                    let key = hero.school_key(f.applies_to.first().unwrap());
                    if hero.skills.contains_key(&key)
                        || !hero
                            .techniques
                            .iter()
                            .any(|t| hero.school_key(&t.school) == key)
                        || self
                            .history
                            .iter()
                            .filter_map(|d| d.player_practice_turn(&key))
                            .filter(|&t| t <= turn)
                            .collect::<BTreeSet<_>>()
                            .len()
                            < PRACTICES_PER_LEVEL
                    {
                        continue;
                    }
                    hero.skills.insert(key.clone(), 1);
                    f.edge = 0;
                    (key, 1)
                }
                _ => continue,
            };
            let last = &mut self.practice.entry(key).or_default().last_gain;
            if last.as_ref().is_none_or(|gain| gain.turn < turn) {
                *last = Some(Gain {
                    turn,
                    day: None,
                    time: None,
                    previous_rank: rank - 1,
                    rank,
                });
            }
        }
    }

    fn xp_multiplier(&self, reader: &str) -> u32 {
        self.facts
            .values()
            .filter(|f| f.subject == "player" && f.visible(reader))
            .filter_map(|f| f.xp_multiplier)
            .fold(1, |total, factor| total.saturating_mul(factor.get()))
    }

    fn rating(&self, key: &str, rank: u8) -> Value {
        let mut row = json!({"rank":rank, "stage":stage_name(rank)});
        if let Some(kind) = self.actors["player"].skill_types.get(key) {
            row["skill_type"] = json!(kind);
        }
        self.actors["player"].show_combination(key, &mut row);
        row
    }

    pub fn skill_ratings(&self) -> Value {
        self.actors["player"]
            .skills
            .iter()
            .map(|(key, &rank)| (key.clone(), self.rating(key, rank)))
            .collect()
    }

    fn progress(&self, key: &str, multiplier: u32) -> Value {
        let rank = self.actors["player"].skills.get(key).copied().unwrap_or(0);
        let practice = self.practice.get(key);
        let tenths = practice.map_or(0, |p| p.xp_tenths);
        let required = threshold(rank);
        let mut row = self.rating(key, rank);
        row["discipline"] = json!(discipline(key));
        row["stage_level"] = json!(rank - stage(rank) as u8 * 10);
        row["max_rank"] = json!(MAX_RANK);
        row["practice_turns"] = json!(tenths / (10 * u64::from(XP_PER_PRACTICE)));
        row["xp"] = json!(tenths as f64 / 10.0);
        row["xp_per_level"] = json!(required);
        row["xp_multiplier"] = json!(multiplier);
        row["needed"] = json!(required / XP_PER_PRACTICE);
        if let Some(gain) = practice.and_then(|p| p.last_gain.as_ref()) {
            row["last_gain"] = json!(gain);
        }
        let names: Vec<_> = self.actors["player"]
            .techniques
            .iter()
            .filter(|t| t.school == key && !t.unique)
            .map(|t| &t.name)
            .collect();
        if !names.is_empty() {
            row["applications"] = json!(names);
        }
        row
    }

    pub fn skill_progress(&self) -> Value {
        self.progress_for("gm")
    }

    pub(super) fn progress_for(&self, reader: &str) -> Value {
        let multiplier = self.xp_multiplier(reader);
        let skills = &self.actors["player"].skills;
        json!(skills
            .keys()
            .map(|k| (k, self.progress(k, multiplier)))
            .collect::<BTreeMap<_, _>>())
    }

    pub(super) fn train(
        &mut self,
        world: &World,
        args: Value,
        turn: u64,
        spent: u64,
    ) -> Result<Value> {
        let lesson: Training = serde_json::from_value(args).map_err(|e| e.to_string())?;
        if lesson.actor.as_deref().is_some_and(|a| a != "player")
            || !skill_name(&lesson.skill)
            || !token(&lesson.focus)
            || !prose(&lesson.reason)
        {
            return Err("practice requires a player skill, exercise focus and reason".into());
        }
        let key = self.actors["player"].skill_key(&lesson.skill);
        let mut result = json!({});
        self.credit(
            world,
            &key,
            turn,
            Activity {
                minutes: Some(lesson.training_minutes),
                with_teacher: lesson.with_teacher,
                challenge: false,
                spent,
            },
            &mut result,
        );
        Ok(result)
    }

    pub(super) fn training_minutes(&self, key: &str, turn: u64) -> u32 {
        self.practice
            .get(key)
            .filter(|p| p.last_turn == Some(turn))
            .and_then(|p| p.training_minutes_this_turn)
            .unwrap_or_default()
    }

    pub fn classified_skill(&self, skill: &str) -> bool {
        let hero = &self.actors["player"];
        hero.skill_types.contains_key(&hero.skill_key(skill))
    }

    pub fn available_training_minutes(&self, turn: u64, skill: &str, elapsed: u64) -> u64 {
        let key = self.actors["player"].skill_key(skill);
        self.practice
            .iter()
            .filter(|(other, p)| **other != key && p.last_turn == Some(turn))
            .filter_map(|(_, p)| p.training_minutes_this_turn)
            .fold(elapsed, |remaining, used| {
                remaining.saturating_sub(u64::from(used))
            })
    }

    pub(super) fn credit(
        &mut self,
        world: &World,
        skill: &str,
        turn: u64,
        activity: Activity,
        result: &mut Value,
    ) {
        let multiplier = self.xp_multiplier("gm");
        let hero = self.actors.get_mut("player").unwrap();
        if activity.minutes.is_some() || activity.spent > 0 {
            hero.skills.entry(skill.into()).or_default();
        }
        let rank = hero.skills.get(skill).copied().unwrap_or(0);
        let practice = self.practice.entry(skill.into()).or_default();
        let minutes = activity.minutes.map(NonZeroU32::get);
        let additional = match minutes {
            Some(total) if practice.last_turn == Some(turn) => {
                total.saturating_sub(practice.training_minutes_this_turn.unwrap_or(0))
            }
            Some(total) => total,
            None if activity.challenge && practice.last_turn != Some(turn) => XP_PER_PRACTICE,
            None => 0,
        };
        let counted = rank < MAX_RANK && (additional > 0 || activity.spent > 0);
        let mut earned = 0;
        if additional > 0 {
            practice.last_turn = Some(turn);
            practice.training_minutes_this_turn = minutes;
        }
        if counted {
            earned = (u64::from(additional) * 10)
                .saturating_add(activity.spent)
                .saturating_mul(u64::from(multiplier));
            if activity.with_teacher {
                earned = earned.saturating_mul(2);
            }
            let mut total = practice.xp_tenths.saturating_add(earned);
            let mut new_rank = rank;
            while new_rank < MAX_RANK {
                let cost = u64::from(threshold(new_rank)) * 10;
                if total < cost {
                    break;
                }
                total -= cost;
                new_rank += 1;
            }
            practice.xp_tenths = if new_rank == MAX_RANK { 0 } else { total };
            if new_rank > rank {
                let clock = world.time_export();
                let gain = Gain {
                    turn,
                    day: clock["day_number"].as_u64(),
                    time: clock["time_of_day"].as_str().map(str::to_owned),
                    previous_rank: rank,
                    rank: new_rank,
                };
                hero.skills.insert(skill.into(), gain.rank);
                let mut event = json!(gain);
                event["skill"] = json!(skill);
                event["discipline"] = json!(discipline(skill));
                event["evolved"] = json!(stage(rank) != stage(new_rank));
                event["stage"] = json!(stage_name(new_rank));
                event["max_rank"] = json!(MAX_RANK);
                result["skill_gain"] = event;
                practice.last_gain = Some(gain);
            }
        }
        result["practice"] = json!({"skill":skill, "counted":counted,"xp_earned":earned as f64 / 10.0,"progress":self.progress(skill, multiplier)});
    }
}
