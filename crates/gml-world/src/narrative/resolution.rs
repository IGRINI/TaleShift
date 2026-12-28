use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    defenses::{self, Effect},
    exchanges::{self, Action},
    sheet::{normalized, prose, token, Sheet, ABILITIES},
    Fact, NarrativeState, Result,
};
use crate::{
    economy::{GearCheck, GearRole},
    World,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Success,
    Partial,
    Stalemate,
    Setback,
    Failure,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Difficulty {
    Routine,
    Tricky,
    Demanding,
    Formidable,
    Legendary,
    Master,
    Archmage,
    Divine,
}

impl Difficulty {
    fn score(self) -> i64 {
        match self {
            Self::Routine => -2,
            Self::Tricky => 1,
            Self::Demanding => 4,
            Self::Formidable => 7,
            Self::Legendary => 11,
            Self::Master => 17,
            Self::Archmage => 21,
            Self::Divine => 25,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    #[serde(default = "player")]
    actor: String,
    intent: String,
    approach: String,
    ability: String,
    skill: Option<String>,
    focus: Option<String>,
    training_minutes: Option<NonZeroU32>,
    #[serde(default)]
    with_teacher: bool,
    technique: Option<String>,
    requires: Option<String>,
    opponent: Option<String>,
    opposition_ability: Option<String>,
    opposition_skill: Option<String>,
    #[serde(default)]
    exchange: Action,
    effect: Option<Effect>,
    difficulty: Option<Difficulty>,
    obstacle: Option<String>,
    #[serde(default)]
    stakes: BTreeMap<Outcome, Vec<Fact>>,
}

fn decisive_loss(outcome: Outcome, actor: &str, opponent: Option<&str>, subject: &str) -> bool {
    opponent.is_some_and(|target| {
        outcome == Outcome::Success && target == subject
            || outcome == Outcome::Failure && actor == subject
    })
}

fn player() -> String {
    "player".into()
}

fn training_bonus(rank: u8) -> u8 {
    match rank {
        0..=10 => rank,
        _ => 10 + (rank - 10) / 4,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Side {
    actor: String,
    ability: String,
    ability_score: u8,
    skill: Option<String>,
    training: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    training_bonus: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    strength_bonus: Option<u8>,
    score: i64,
    factors: Vec<Fact>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Decision {
    id: String,
    sequence: usize,
    intent: String,
    approach: String,
    place: String,
    turn: u64,
    actor: Side,
    opponent: Option<Side>,
    obstacle: Option<String>,
    resistance: i64,
    outcome: Outcome,
    pub(super) consequences: Vec<Fact>,
    visible: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    private_defense: bool,
}

impl Decision {
    pub(super) fn player_practice_turn(&self, skill: &str) -> Option<u64> {
        (self.visible && self.actor.actor == "player" && self.actor.skill.as_deref() == Some(skill))
            .then_some(self.turn)
    }

    pub(super) fn project(&self, reader: &str) -> Option<Value> {
        let gm = reader == "gm";
        if !gm && (reader != "player" || !self.visible) {
            return None;
        }
        let side = |s: &Side| {
            let mut view = json!({"actor":s.actor,"ability":s.ability,"skill":s.skill,
                "factors":s.factors.iter().filter(|f| f.visible(reader)).map(|f|&f.text).collect::<Vec<_>>()});
            if gm || s.actor == reader && s.factors.iter().all(|f| f.visible(reader)) {
                view["ability_score"] = json!(s.ability_score);
                view["training"] = json!(s.training);
                if let Some(bonus) = s.training_bonus {
                    view["training_bonus"] = json!(bonus);
                }
                if let Some(bonus) = s.strength_bonus {
                    view["strength_bonus"] = json!(bonus);
                }
                view["score"] = json!(s.score);
            }
            if gm && s.skill.is_some() {
                view["stage"] = json!(super::progression::stage_name(s.training));
            }
            view
        };
        let disclosed = gm
            || !self.private_defense
                && std::iter::once(&self.actor)
                    .chain(self.opponent.iter())
                    .flat_map(|s| &s.factors)
                    .all(|f| f.visible(reader));
        let mut assessment = json!({"actor":side(&self.actor),"opposition":self.opponent.as_ref().map(side),
            "obstacle":self.obstacle.as_ref().filter(|_|disclosed)});
        if gm || self.opponent.is_none() && disclosed {
            assessment["resistance"] = json!(self.resistance);
        }
        if gm {
            assessment["margin"] = json!(self.actor.score - self.resistance);
        }
        Some(
            json!({"id":if gm {self.id.clone()} else {format!("exchange_{}",self.sequence)},"actor":self.actor.actor,"opponent":self.opponent.as_ref().map(|o|&o.actor),
            "intent":disclosed.then_some(&self.intent),"approach":disclosed.then_some(&self.approach),"place":self.place,"turn":self.turn,"outcome":self.outcome,
            "assessment":assessment,"consequences":self.consequences.iter().filter_map(|f|f.view(reader)).collect::<Vec<_>>()}),
        )
    }
}

impl NarrativeState {
    pub(super) fn restore_legacy_defeats(&mut self) {
        let aliases: Vec<_> = self
            .facts
            .iter()
            .filter(|(id, f)| f.key == "condition.taken_out" && self.resolved_facts.contains(*id))
            .map(|(id, f)| (id.clone(), f.clone()))
            .collect();
        for (id, mut fact) in aliases {
            let Some(decision) = self.history.iter().rev().find(|d| {
                d.consequences.iter().any(|f| {
                    f.subject == fact.subject
                        && matches!(f.key.as_str(), "taken_out" | "condition.taken_out")
                })
            }) else {
                continue;
            };
            if !decision.consequences.contains(&fact)
                || !decisive_loss(
                    decision.outcome,
                    &decision.actor.actor,
                    decision.opponent.as_ref().map(|side| side.actor.as_str()),
                    &fact.subject,
                )
            {
                continue;
            }
            fact.normalize_defeat_key();
            self.facts.remove(&id);
            self.resolved_facts.remove(&id);
            self.resolved_facts.insert(fact.id());
            self.facts.entry(fact.id()).or_insert(fact);
        }
    }

    pub(super) fn fact_views<'a>(
        &self,
        facts: impl Iterator<Item = &'a Fact>,
        reader: &str,
    ) -> Vec<Value> {
        if reader != "gm" {
            return facts.filter_map(|fact| fact.view(reader)).collect();
        }
        let mut checks = BTreeMap::new();
        for decision in &self.history {
            let Some(skill) = decision.actor.skill.as_deref() else {
                continue;
            };
            if decision.actor.actor != "player" || decision.opponent.is_some() {
                continue;
            }
            for fact in &decision.consequences {
                if fact.subject == "player" {
                    checks.insert(fact.key.as_str(), (fact, skill, decision.actor.training));
                }
            }
        }
        facts
            .map(|fact| {
                let mut view = json!(fact);
                if let Some(&(recorded, skill, rank)) = checks.get(fact.key.as_str()) {
                    if recorded == fact {
                        view["skill_at_check"] = json!({skill:rank});
                    }
                }
                view
            })
            .collect()
    }

    pub(super) fn sheet(&self, world: &World, id: &str) -> Result<Sheet> {
        if id == "player" {
            return self
                .actors
                .get(id)
                .cloned()
                .ok_or_else(|| "missing player".into());
        }
        if let Some(instance) = world.present_creature(id) {
            let c = &instance.template;
            return Ok(Sheet {
                name: instance.name.clone(),
                abilities: c.abilities.clone(),
                skills: c
                    .skills
                    .iter()
                    .map(|(key, value)| (normalized(key), *value))
                    .collect(),
                skill_types: BTreeMap::new(),
                specialties: BTreeMap::new(),
                techniques: Vec::new(),
            });
        }
        if !world.scene.present_npcs.contains(id) {
            return Err(format!("opponent or actor is absent from the scene: {id}"));
        }
        if let Some(sheet) = self.actors.get(id) {
            return Ok(sheet.clone());
        }
        let npc = world.npcs.get(id).ok_or("unknown actor")?;
        Sheet::read(&json!({"name":npc.name,"abilities":npc.abilities,"skills":npc.skills}))
    }

    fn side(
        &self,
        world: &World,
        actor: &str,
        ability: &str,
        skill: Option<&str>,
        role: GearRole,
    ) -> Result<Side> {
        if self.is_taken_out(actor) {
            return Err("this participant has been taken out of the exchange".into());
        }
        let ability = normalized(ability);
        if !ABILITIES.contains(&ability.as_str()) {
            return Err("unknown comparative ability".into());
        }
        if skill.is_some_and(|s| !super::sheet::skill_name(s)) {
            return Err("invalid skill name".into());
        }
        let sheet = self.sheet(world, actor)?;
        let skill = skill.map(|name| sheet.skill_key(name));
        let training = skill.as_deref().map_or(Ok(0), |key| sheet.training(key))?;
        let ability_score = sheet.abilities[&ability];
        let kind = skill.as_ref().and_then(|key| sheet.skill_types.get(key));
        let scopes = world.narrative_scopes();
        let mut factors: Vec<_> = self
            .facts
            .values()
            .filter(|f| {
                if f.edge == 0 {
                    return false;
                }
                let applies = f.applies_to.iter().any(|tag| {
                    let tag = normalized(tag);
                    tag == ability
                        || kind.is_some_and(|k| {
                            tag == k.target()
                                || *k == super::sheet::SkillType::Hybrid
                                    && matches!(tag.as_str(), "type:physical" | "type:magical")
                        })
                        || skill.as_ref().is_some_and(|s| *s == sheet.skill_key(&tag))
                });
                if !applies || f.subject == actor {
                    return applies;
                }
                let nearest = scopes
                    .iter()
                    .find(|scope| self.facts.contains_key(&format!("{scope}/{}", f.key)));
                nearest.is_some_and(|scope| *scope == f.subject)
            })
            .cloned()
            .collect();
        if actor == "player" {
            let skill_type = kind.map(|k| k.target()).or_else(|| {
                skill
                    .as_deref()
                    .and_then(super::magic::school_id)
                    .map(|_| "type:magical")
            });
            let discipline = skill.as_deref().map(super::progression::discipline);
            for (id, text, edge) in world.economy.check_bonuses(GearCheck {
                ability: &ability,
                skill: discipline.as_deref(),
                skill_type,
                role,
            }) {
                factors.push(Fact {
                    subject: "player".into(),
                    key: format!("gear.{id}"),
                    text,
                    edge,
                    readers: BTreeSet::from(["player".to_owned()]),
                    applies_to: BTreeSet::from([ability.clone()]),
                    recovery: String::new(),
                    portable: None,
                    xp_multiplier: None,
                    mana: None,
                    stamina: None,
                });
            }
        }
        let edge: i64 = factors.iter().map(|f| i64::from(f.edge)).sum();
        let strength_bonus = world
            .present_creature(actor)
            .filter(|c| training > 0 && c.template.strength > 10)
            .map(|c| c.template.strength - 10);
        let bonus = training_bonus(training);
        let score = (i64::from(ability_score) - 10).div_euclid(2)
            + i64::from(bonus)
            + edge
            + i64::from(strength_bonus.unwrap_or_default());
        Ok(Side {
            actor: actor.into(),
            ability,
            ability_score,
            skill,
            training,
            training_bonus: Some(bonus),
            strength_bonus,
            score,
            factors,
        })
    }

    pub(super) fn resolve(
        &mut self,
        world: &World,
        id: &str,
        args: Value,
        turn: u64,
        spent: u64,
    ) -> Result<Value> {
        let mut c: Check = serde_json::from_value(args).map_err(|e| e.to_string())?;
        if !prose(&c.intent) || !prose(&c.approach) {
            return Err("intent and approach are required".into());
        }
        if let Some(key) = &c.requires {
            if !self.effective_capability(world, &c.actor, key) {
                return Err("required capability has not been established".into());
            }
        }
        if let Some(technique) = &c.technique {
            let sheet = self.sheet(world, &c.actor)?;
            let known = sheet
                .techniques
                .iter()
                .find(|t| t.has_name(technique))
                .ok_or("unknown technique")?;
            let school = sheet.school_key(&known.school);
            if c.skill
                .as_deref()
                .is_some_and(|key| sheet.skill_key(key) != school)
            {
                return Err("technique must use its recorded school".into());
            }
            c.skill = Some(school);
        }
        if c.with_teacher && c.training_minutes.is_none() {
            return Err("with_teacher requires a training session".into());
        }
        if c.focus.is_some() != c.training_minutes.is_some() {
            return Err("training requires both focus and training_minutes".into());
        }
        if c.focus
            .as_deref()
            .is_some_and(|f| !token(f) || c.actor != "player" || c.skill.is_none())
        {
            return Err("a practice focus requires a player skill and a specific exercise".into());
        }
        let defending = c.exchange == Action::Defend;
        if c.exchange != Action::Other && (c.training_minutes.is_some() || c.opponent.is_none()) {
            return Err(
                "a combat exchange requires an opponent and cannot be a training session".into(),
            );
        }
        let mut actor = self.side(
            world,
            &c.actor,
            &c.ability,
            c.skill.as_deref(),
            GearRole::Action,
        )?;
        let (mut opponent,mut resistance) = match (c.opponent.as_deref(), c.difficulty) {
            (Some(id), None) if id != c.actor && c.obstacle.is_none() => {
                let opposition_ability = c.opposition_ability.as_deref().ok_or("opposition_ability required")?;
                let role = match (defending, c.effect) {
                    (true, Some(Effect::Physical)) => GearRole::Defense,
                    (true, Some(_)) => GearRole::Action,
                    _ => GearRole::Opposition,
                };
                let opposing = self.side(world, id, opposition_ability, c.opposition_skill.as_deref(), role)?;
                let resistance = opposing.score;
                (Some(opposing),resistance)
            }
            (None, Some(d)) if c.opposition_ability.is_none() && c.opposition_skill.is_none()
                && c.obstacle.as_deref().is_some_and(prose) => (None,d.score()),
            _ => return Err("use a distinct present opponent and opposition_ability OR a named difficulty and concrete obstacle".into()),
        };
        let place = super::place(world);
        for (branch, rows) in &mut c.stakes {
            if rows.len() > 3 {
                return Err("at most three consequences per outcome".into());
            }
            let mut ids = BTreeSet::new();
            for f in rows {
                if f.subject == "scene" {
                    f.subject = place.into();
                }
                f.normalize_defeat_key();
                f.validate()?;
                if f.key == "taken_out"
                    && !decisive_loss(*branch, &c.actor, c.opponent.as_deref(), &f.subject)
                {
                    return Err("taken_out requires a decisive opposed result for its loser".into());
                }
                if f.subject != c.actor
                    && c.opponent.as_ref() != Some(&f.subject)
                    && f.subject != place
                    && f.subject != "world"
                {
                    return Err("consequence subject outside this exchange".into());
                }
                if !ids.insert(f.id()) {
                    return Err("duplicate consequence".into());
                }
            }
        }
        let defense = self.creature_defense(
            world,
            defenses::Check {
                actor: &c.actor,
                opponent: c.opponent.as_deref(),
                effect: if defending { None } else { c.effect },
                magical: actor.actor == "player"
                    && actor.skill.as_deref().is_some_and(|key| {
                        let sheet = &self.actors["player"];
                        matches!(
                            sheet.skill_types.get(key),
                            Some(
                                super::sheet::SkillType::Magical | super::sheet::SkillType::Hybrid
                            )
                        ) || super::magic::school_id(key).is_some()
                            || c.technique.as_deref().is_some_and(|name| {
                                sheet
                                    .techniques
                                    .iter()
                                    .any(|t| t.has_name(name) && t.spell_power.is_some())
                            })
                    }),
                combat: c.exchange == Action::Attack,
                stakes: &c.stakes,
            },
        )?;
        if let Some(target) = &mut opponent {
            target.score += defense.bonus;
            resistance = target.score;
        }
        let opening_bonus =
            self.exchanges
                .attack_bonus(world, &c.actor, c.opponent.as_deref(), c.exchange);
        actor.score += opening_bonus;
        let visible_actor = |subject: &str| {
            if let Some(creature) = world.present_creature(subject) {
                return creature.visible;
            }
            subject == "player" || world.scene.presence.get(subject).is_some_and(|p| p.visible)
        };
        let visible = visible_actor(&actor.actor)
            && opponent.as_ref().is_none_or(|s| visible_actor(&s.actor));
        let challenge = visible
            && (actor.actor == "player" || defending)
            && (opponent.is_some() || resistance >= 1);
        let activity = super::progression::Activity {
            minutes: c.training_minutes,
            with_teacher: c.with_teacher,
            challenge,
            spent,
        };
        let mut award = json!({});
        let session_skill = actor
            .skill
            .as_deref()
            .filter(|_| c.training_minutes.is_some() && opponent.is_none());
        if let Some(skill) = session_skill {
            self.credit(world, skill, turn, activity, &mut award);
            let rank = self.actors["player"].training(skill)?;
            let bonus = training_bonus(rank);
            actor.score += i64::from(bonus) - i64::from(training_bonus(actor.training));
            actor.training = rank;
            actor.training_bonus = Some(bonus);
        }
        let outcome = match actor.score - resistance {
            3.. => Outcome::Success,
            1..=2 => Outcome::Partial,
            0 => Outcome::Stalemate,
            -2..=-1 => Outcome::Setback,
            _ => Outcome::Failure,
        };
        let exchange = self.exchanges.resolve(
            world,
            exchanges::Check {
                action: c.exchange,
                actor: &c.actor,
                opponent: c.opponent.as_deref(),
                turn,
                outcome,
                stakes: &c.stakes,
                opening: defense.opening,
            },
        )?;
        let consequences = c.stakes.get(&outcome).cloned().unwrap_or_default();
        for f in &consequences {
            let id = f.id();
            if opponent.is_some() {
                self.resolved_facts.insert(id.clone());
            } else {
                self.resolved_facts.remove(&id);
            }
            self.facts.insert(id, f.clone());
        }
        if session_skill.is_none() && (spent > 0 || challenge || visible && c.focus.is_some()) {
            let player_side = if defending {
                opponent.as_ref()
            } else {
                Some(&actor)
            };
            if let Some(skill) = player_side
                .filter(|s| s.actor == "player")
                .and_then(|s| s.skill.as_deref())
            {
                self.credit(world, skill, turn, activity, &mut award);
            }
        }
        let decision = Decision {
            id: id.into(),
            sequence: self.history.len() + 1,
            intent: c.intent,
            approach: c.approach,
            place: place.into(),
            turn,
            actor,
            opponent,
            obstacle: c.obstacle,
            resistance,
            outcome,
            consequences,
            visible,
            private_defense: defense.private,
        };
        let mut view = decision.project("gm").unwrap();
        if let Some(status) = exchange {
            view["exchange"] = status;
        }
        if let Some(effect) = c.effect {
            view["assessment"]["effect"] = json!(effect);
            if !defending {
                view["assessment"]["defense"] = json!(defense);
            }
        }
        if opening_bonus != 0 {
            view["assessment"]["opening_bonus"] = json!(opening_bonus);
        }
        view.as_object_mut()
            .unwrap()
            .append(award.as_object_mut().unwrap());
        self.history.push(decision);
        Ok(view)
    }
}
