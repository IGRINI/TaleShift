use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    sheet::{normalized, prose, token, Sheet, ABILITIES},
    Fact, NarrativeState, Result,
};
use crate::World;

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
}

impl Difficulty {
    fn score(self) -> i16 {
        match self {
            Self::Routine => -2,
            Self::Tricky => 1,
            Self::Demanding => 4,
            Self::Formidable => 7,
            Self::Legendary => 11,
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
    technique: Option<String>,
    requires: Option<String>,
    opponent: Option<String>,
    opposition_ability: Option<String>,
    opposition_skill: Option<String>,
    difficulty: Option<Difficulty>,
    obstacle: Option<String>,
    #[serde(default)]
    stakes: BTreeMap<Outcome, Vec<Fact>>,
}

fn player() -> String {
    "player".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Side {
    actor: String,
    ability: String,
    ability_score: u8,
    skill: Option<String>,
    training: u8,
    score: i16,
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
    resistance: i16,
    outcome: Outcome,
    pub(super) consequences: Vec<Fact>,
    visible: bool,
}

impl Decision {
    fn practice_signature(&self) -> String {
        let factors = |s: &Side| {
            s.factors
                .iter()
                .map(|f| json!([f.subject, f.key, f.edge]))
                .collect::<Vec<_>>()
        };
        json!([
            self.place,
            self.actor.ability,
            self.resistance,
            self.opponent
                .as_ref()
                .map(|s| (&s.actor, &s.ability, &s.skill)),
            factors(&self.actor),
            self.opponent.as_ref().map(factors).unwrap_or_default()
        ])
        .to_string()
    }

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
                view["score"] = json!(s.score);
            }
            view
        };
        let disclosed = gm
            || std::iter::once(&self.actor)
                .chain(self.opponent.iter())
                .flat_map(|s| &s.factors)
                .all(|f| f.visible(reader));
        let mut assessment = json!({"actor":side(&self.actor),"opposition":self.opponent.as_ref().map(side),
            "obstacle":self.obstacle.as_ref().filter(|_|disclosed)});
        if gm || self.opponent.is_none() && disclosed {
            assessment["resistance"] = json!(self.resistance);
        }
        Some(
            json!({"id":if gm {self.id.clone()} else {format!("exchange_{}",self.sequence)},"actor":self.actor.actor,"opponent":self.opponent.as_ref().map(|o|&o.actor),
            "intent":disclosed.then_some(&self.intent),"approach":disclosed.then_some(&self.approach),"place":self.place,"turn":self.turn,"outcome":self.outcome,
            "assessment":assessment,"consequences":self.consequences.iter().filter_map(|f|f.view(reader)).collect::<Vec<_>>()}),
        )
    }
}

impl NarrativeState {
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

    fn side(&self, world: &World, actor: &str, ability: &str, skill: Option<&str>) -> Result<Side> {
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
        let training = skill
            .as_ref()
            .and_then(|s| sheet.skills.get(s))
            .copied()
            .unwrap_or(0);
        let ability_score = sheet.abilities[&ability];
        let scopes = world.narrative_scopes();
        let factors: Vec<_> = self
            .facts
            .values()
            .filter(|f| {
                if f.edge == 0 {
                    return false;
                }
                let applies = f.applies_to.iter().any(|tag| {
                    let tag = normalized(tag);
                    tag == ability || skill.as_ref().is_some_and(|s| *s == sheet.skill_key(&tag))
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
        let edge: i32 = factors.iter().map(|f| i32::from(f.edge)).sum();
        let score = (i16::from(ability_score) - 10).div_euclid(2)
            + i16::from(training)
            + edge.clamp(-4, 4) as i16;
        Ok(Side {
            actor: actor.into(),
            ability,
            ability_score,
            skill,
            training,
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
        if c.focus
            .as_deref()
            .is_some_and(|f| !token(f) || c.actor != "player" || c.skill.is_none())
        {
            return Err("a practice focus requires a player skill and a specific exercise".into());
        }
        let actor = self.side(world, &c.actor, &c.ability, c.skill.as_deref())?;
        let (opponent,resistance) = match (c.opponent.as_deref(), c.difficulty) {
            (Some(id), None) if id != c.actor && c.obstacle.is_none() => {
                let opposition_ability = c.opposition_ability.as_deref().ok_or("opposition_ability required")?;
                let opposing = self.side(world, id, opposition_ability, c.opposition_skill.as_deref())?;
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
                f.validate()?;
                if f.key == "taken_out"
                    && !(c.opponent.is_some()
                        && (*branch == Outcome::Success && c.opponent.as_ref() == Some(&f.subject)
                            || *branch == Outcome::Failure && f.subject == c.actor))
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
        let outcome = match actor.score - resistance {
            3.. => Outcome::Success,
            1..=2 => Outcome::Partial,
            0 => Outcome::Stalemate,
            -2..=-1 => Outcome::Setback,
            _ => Outcome::Failure,
        };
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
        let visible_actor = |subject: &str| {
            if let Some(creature) = world.present_creature(subject) {
                return creature.visible;
            }
            subject == "player" || world.scene.presence.get(subject).is_some_and(|p| p.visible)
        };
        let visible = visible_actor(&actor.actor)
            && opponent.as_ref().is_none_or(|s| visible_actor(&s.actor));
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
        };
        let mut view = decision.project("gm").unwrap();
        if let Some(skill) = &decision.actor.skill {
            if visible
                && decision.actor.actor == "player"
                && (c.focus.is_some() || decision.opponent.is_some() || resistance >= 1)
            {
                let signature = c
                    .focus
                    .as_deref()
                    .map_or_else(|| decision.practice_signature(), Self::drill);
                self.credit(world, skill, turn, signature, c.focus.is_some(), &mut view);
            }
        }
        self.history.push(decision);
        Ok(view)
    }
}
