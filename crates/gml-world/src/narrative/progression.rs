use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    sheet::{normalized, prose, skill_name, token, Sheet},
    NarrativeState, Result,
};
use crate::World;

const PRACTICES_PER_LEVEL: usize = 3;
const MAX_RANK: u8 = 10;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Practice {
    turns: BTreeSet<u64>,
    situations: BTreeSet<String>,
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
    reason: String,
}

fn discipline(key: &str) -> Cow<'_, str> {
    let key = key
        .strip_suffix(" · мастерство")
        .or_else(|| key.strip_suffix(" · mastery"))
        .unwrap_or(key);
    let base = ["основы ", "basics of ", "advanced "]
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
        self.skills
            .keys()
            .find(|key| discipline(key) == base)
            .cloned()
            .unwrap_or_else(|| base.into_owned())
    }

    pub(super) fn skill_key(&self, name: &str) -> String {
        let key = self.school_key(name);
        if self.skills.contains_key(&key) {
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
    }

    pub(super) fn restore_legacy_gains(&mut self) {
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

    fn progress(&self, key: &str) -> Value {
        let rank = self.actors["player"].skills.get(key).copied().unwrap_or(0);
        let practice = self.practice.get(key);
        let mut row = json!({
            "discipline":discipline(key), "rank":rank,
            "stage":if rank == MAX_RANK { "advanced" } else { "basic" },
            "practice_turns":practice.map_or(0, |p| p.turns.len()),
            "needed":PRACTICES_PER_LEVEL
        });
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
        let skills = &self.actors["player"].skills;
        json!(skills
            .keys()
            .map(|k| (k, self.progress(k)))
            .collect::<BTreeMap<_, _>>())
    }

    pub(super) fn train(&mut self, world: &World, args: Value, turn: u64) -> Result<Value> {
        let lesson: Training = serde_json::from_value(args).map_err(|e| e.to_string())?;
        if lesson.actor.as_deref().is_some_and(|a| a != "player")
            || !skill_name(&lesson.skill)
            || !token(&lesson.focus)
            || !prose(&lesson.reason)
        {
            return Err(
                "practice requires a player skill, distinct exercise focus and reason".into(),
            );
        }
        let key = self.actors["player"].skill_key(&lesson.skill);
        let mut result = json!({});
        self.credit(
            world,
            &key,
            turn,
            Self::drill(&lesson.focus),
            true,
            &mut result,
        );
        Ok(result)
    }

    pub(super) fn drill(focus: &str) -> String {
        json!(["practice", normalized(focus)]).to_string()
    }

    pub(super) fn credit(
        &mut self,
        world: &World,
        skill: &str,
        turn: u64,
        signature: String,
        deliberate: bool,
        result: &mut Value,
    ) {
        let hero = self.actors.get_mut("player").unwrap();
        if deliberate {
            hero.skills.entry(skill.into()).or_default();
        }
        let rank = hero.skills.get(skill).copied().unwrap_or(0);
        let practice = self.practice.entry(skill.into()).or_default();
        let counted = rank < MAX_RANK
            && !practice.turns.contains(&turn)
            && practice.last_gain.as_ref().is_none_or(|g| g.turn != turn)
            && practice.situations.insert(signature);
        if counted {
            practice.turns.insert(turn);
            if practice.turns.len() >= PRACTICES_PER_LEVEL {
                let clock = world.time_export();
                let gain = Gain {
                    turn,
                    day: clock["day_number"].as_u64(),
                    time: clock["time_of_day"].as_str().map(str::to_owned),
                    previous_rank: rank,
                    rank: rank + 1,
                };
                hero.skills.insert(skill.into(), gain.rank);
                let mut event = json!(gain);
                event["skill"] = json!(skill);
                event["discipline"] = json!(discipline(skill));
                event["evolved"] = json!(gain.rank == MAX_RANK);
                result["skill_gain"] = event;
                *practice = Practice {
                    last_gain: Some(gain),
                    ..Practice::default()
                };
            }
        }
        result["practice"] =
            json!({"skill":skill, "counted":counted,"progress":self.progress(skill)});
    }
}
