use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Check {
    pub id: String,
    pub stage: String,
    pub action: String,
    pub actor: String,
    pub opponent: Option<String>,
    pub intent: String,
    pub skill: String,
    pub opposition_skill: String,
    pub difficulty: i32,
    pub track: String,
    pub dice: Vec<i32>,
    pub opposition_dice: Vec<i32>,
    pub total: i32,
    pub opposition: i32,
    pub active_bonus: i32,
    pub defense_bonus: i32,
    pub paid: BTreeSet<(String, String)>,
    pub existing: Option<String>,
    pub aspect_label: String,
    pub aspect_owner: String,
    pub hidden: bool,
    pub hit: i32,
    pub recovery: Option<(String, String)>,
    pub next: Option<String>,
    #[serde(default)]
    pub zone_targets: Vec<String>,
    #[serde(default)]
    pub zone_defenses: BTreeMap<String, (Vec<i32>, i32)>,
    #[serde(default)]
    pub zone_index: usize,
    #[serde(default)]
    pub minor_cost: Option<String>,
    #[serde(default)]
    pub major_cost: Option<String>,
    #[serde(default)]
    pub task: Option<(String, String, Option<String>)>,
    #[serde(default)]
    pub helpers: Vec<String>,
    #[serde(default)]
    pub reveal_on_failure: bool,
    #[serde(default)]
    pub gm_passed: bool,
    #[serde(default)]
    pub player_choice: Option<Value>,
}

impl Check {
    pub(super) fn player_involved(&self) -> bool {
        self.actor == PLAYER
            || self.opponent.as_deref() == Some(PLAYER)
            || self.helpers.iter().any(|id| id == PLAYER)
            || (self.stage == "before_roll" && self.zone_targets.iter().any(|id| id == PLAYER))
    }
    pub(super) fn snapshot(&self) -> Value {
        json!({"id":self.id,"stage":self.stage,"actor":self.actor,"action":self.action,"opponent":self.opponent,"intent":self.intent,
            "skill":self.skill,"opposition_skill":self.opposition_skill,"dice":self.dice,"opposition_dice":self.opposition_dice,
            "total":self.total,"opposition":self.opposition,"shifts":self.total-self.opposition,"hit":self.hit,"track":self.track,"targets":self.zone_targets,"target_index":self.zone_index,"minor_cost":self.minor_cost,"major_cost":self.major_cost,"helpers":self.helpers})
    }
}

fn four(rng: &mut MersenneTwister) -> Vec<i32> {
    (0..4).map(|_| rng.randint(-1, 1) as i32).collect()
}

impl FateState {
    fn stunt_bonus(
        &self,
        actor: &str,
        skill: &str,
        action: &str,
        stunt_id: Option<&Value>,
        a: &Value,
    ) -> FateResult<i32> {
        let Some(id) = stunt_id else { return Ok(0) };
        let name = id.as_str().ok_or("invalid_stunt")?;
        let stunt = self
            .actor(actor)?
            .stunts
            .iter()
            .find(|t| t.name == name)
            .ok_or("unknown_stunt")?;
        if !stunt.skill.eq_ignore_ascii_case(skill)
            || stunt.action != action
            || stunt.condition.is_empty()
        {
            return Err("inapplicable_stunt".into());
        }
        field(a, "stunt_reason")?;
        Ok(stunt.bonus)
    }
    pub(super) fn open(&mut self, a: &Value, rng: &mut MersenneTwister) -> FateResult<Value> {
        self.open_single(a, rng, false)
    }
    pub(super) fn open_single(
        &mut self,
        a: &Value,
        rng: &mut MersenneTwister,
        area: bool,
    ) -> FateResult<Value> {
        self.require_idle()?;
        let actor = optional(a, "actor", PLAYER);
        let action = field(a, "action")?;
        if !matches!(action, "overcome" | "create_advantage" | "attack") {
            return Err("invalid_action".into());
        }
        let skill = field(a, "skill")?;
        self.actor(actor)?.skill(skill)?;
        let opponent = a
            .get("opponent")
            .map(|_| field(a, "opponent"))
            .transpose()?;
        if opponent == Some(actor) && !area {
            return Err("cannot_oppose_self".into());
        }
        if action == "attack" && opponent.is_none() {
            return Err("attack_requires_defender".into());
        }
        if let Some(c) = &self.conflict {
            c.check_turn(actor, opponent)?;
        }
        let track = optional(a, "track", "physical");
        if !matches!(track, "mental" | "physical") {
            return Err("invalid_stress_track".into());
        }
        let os = optional(
            a,
            "opposition_skill",
            if track == "physical" {
                "Athletics"
            } else {
                "Will"
            },
        );
        let mut defense_bonus = 0;
        let difficulty = if let Some(other) = opponent {
            self.actor(other)?.skill(os)?;
            defense_bonus = self.stunt_bonus(other, os, "defend", a.get("defense_stunt"), a)?;
            0
        } else {
            number(a, "difficulty", -4, 12)?
        };
        let mut active_bonus = self.stunt_bonus(actor, skill, action, a.get("stunt"), a)?;
        let mut helpers = Vec::new();
        if let Some(raw) = a.get("helpers") {
            let best = self.actor(actor)?.skill(skill)?;
            for h in raw.as_array().ok_or("invalid_helpers")? {
                let id = h.as_str().ok_or("invalid_helper")?;
                let rank = self.actor(id)?.skill(skill)?;
                if rank < 1
                    || rank > best
                    || id == actor
                    || Some(id) == opponent
                    || helpers.iter().any(|h| h == id)
                {
                    return Err("ineligible_helper".into());
                }
                if let Some(conflict) = &self.conflict {
                    if conflict.sides.get(id) != conflict.sides.get(actor)
                        || conflict.acted.contains(id)
                        || conflict.out.contains(id)
                    {
                        return Err("helper_unavailable".into());
                    }
                }
                helpers.push(id.to_string());
            }
            active_bonus += (helpers.len() as i32).min(best);
        }
        if action == "attack" {
            let usual = if track == "mental" {
                skill.eq_ignore_ascii_case("Provoke")
            } else {
                ["Shoot", "Fight"]
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(skill))
            };
            if !usual && a.get("stunt").is_none() && a.get("technique_id").is_none() {
                field(a, "permission_reason")?;
            }
            let normal_defense = if track == "mental" {
                os.eq_ignore_ascii_case("Will")
            } else {
                os.eq_ignore_ascii_case("Athletics")
                    || (os.eq_ignore_ascii_case("Fight") && skill.eq_ignore_ascii_case("Fight"))
            };
            if !normal_defense && a.get("defense_stunt").is_none() {
                field(a, "defense_permission_reason")?;
            }
        }
        if let Some(id) = a.get("technique_id").and_then(Value::as_str) {
            let id = self
                .technique_redirects
                .get(id)
                .map(String::as_str)
                .unwrap_or(id);
            let t = self.techniques.get(id).ok_or("unknown_technique")?;
            if !t.students.contains(actor)
                || t.action != action
                || !t.skill.eq_ignore_ascii_case(skill)
            {
                return Err("inapplicable_technique".into());
            }
        }
        let existing = a
            .get("aspect_id")
            .map(|_| field(a, "aspect_id").map(str::to_owned))
            .transpose()?;
        let hidden = if let Some(ref id) = existing {
            let asp = self
                .aspects
                .get(id)
                .filter(|x| x.active)
                .ok_or("unknown_aspect")?;
            !asp.visible(actor)
        } else {
            false
        };
        let label = optional(
            a,
            "aspect_name",
            if action == "create_advantage" {
                ""
            } else {
                "Мгновенное преимущество"
            },
        );
        if action == "create_advantage" && existing.is_none() && label.trim().is_empty() {
            return Err("missing_aspect_name".into());
        }
        let aspect_owner = optional(a, "aspect_owner", opponent.unwrap_or("scene"));
        let check = Check {
            gm_passed: false,
            player_choice: None,
            reveal_on_failure: a.get("reveal_on_failure").and_then(Value::as_bool) == Some(true),
            helpers,
            task: self.task_for_check(a, action)?,
            id: field(a, "request_id")?.into(),
            stage: "before_roll".into(),
            action: action.into(),
            actor: actor.into(),
            opponent: opponent.map(str::to_owned),
            intent: field(a, "intent")?.into(),
            skill: skill.into(),
            opposition_skill: os.into(),
            difficulty,
            track: track.into(),
            dice: Vec::new(),
            opposition_dice: Vec::new(),
            total: 0,
            opposition: 0,
            active_bonus,
            defense_bonus,
            paid: BTreeSet::new(),
            existing,
            aspect_label: label.into(),
            aspect_owner: aspect_owner.into(),
            hidden,
            hit: 0,
            recovery: None,
            next: None,
            zone_targets: Vec::new(),
            zone_defenses: BTreeMap::new(),
            zone_index: 0,
            minor_cost: a
                .get("minor_cost")
                .map(|_| field(a, "minor_cost").map(str::to_owned))
                .transpose()?,
            major_cost: a
                .get("major_cost")
                .map(|_| field(a, "major_cost").map(str::to_owned))
                .transpose()?,
        };
        let wait = area || self.conflict.is_some() && check.player_involved();
        self.pending = Some(check);
        if wait {
            Ok(self.pending.as_ref().unwrap().snapshot())
        } else {
            self.roll(rng)
        }
    }
    pub(super) fn roll(&mut self, rng: &mut MersenneTwister) -> FateResult<Value> {
        let mut c = self.pending.take().ok_or("no_pending_check")?;
        if c.stage != "before_roll" {
            return Err("already_rolled".into());
        }
        let actor = self.actor(&c.actor)?.skill(&c.skill)?;
        c.dice = four(rng);
        c.total = actor + c.dice.iter().sum::<i32>() + c.active_bonus;
        c.opposition = if let Some(id) = &c.opponent {
            c.opposition_dice = four(rng);
            self.actor(id)?.skill(&c.opposition_skill)?
                + c.opposition_dice.iter().sum::<i32>()
                + c.defense_bonus
        } else {
            c.difficulty
        };
        for id in c.zone_targets.iter().skip(1) {
            let dice = four(rng);
            let total = self.actor(id)?.skill(&c.opposition_skill)? + dice.iter().sum::<i32>();
            c.zone_defenses.insert(id.clone(), (dice, total));
        }
        c.stage = "rolled".into();
        let out = c.snapshot();
        self.pending = Some(c);
        Ok(out)
    }
    pub(super) fn check_id(&self, a: &Value) -> FateResult<()> {
        if self.pending.as_ref().map(|c| c.id.as_str()) != Some(field(a, "check_id")?) {
            return Err("stale_check_id".into());
        }
        Ok(())
    }
    pub(super) fn invoke(&mut self, a: &Value, rng: &mut MersenneTwister) -> FateResult<Value> {
        self.check_id(a)?;
        let mut c = self.pending.take().ok_or("no_pending_check")?;
        if c.stage != "rolled" && !(c.stage == "gm_response" && a["_source"] == "gm") {
            return Err("not_invoke_window".into());
        }
        c.stage = "rolled".into();
        c.gm_passed = false;
        c.player_choice = None;
        let actor = optional(a, "actor", PLAYER);
        if actor != "gm" {
            self.actor(actor)?;
        }
        let defense = optional(
            a,
            "side",
            if c.opponent.as_deref() == Some(actor) {
                "opposition"
            } else {
                "actor"
            },
        ) == "opposition";
        if c.zone_index > 0 && !defense {
            return Err("zone_attack_already_applied".into());
        }
        let aid = field(a, "aspect_id")?;
        let asp = self
            .aspects
            .get(aid)
            .filter(|x| x.active && x.visible(actor))
            .ok_or("unknown_aspect")?
            .clone();
        let free = a.get("free").and_then(Value::as_bool) == Some(true);
        if free {
            let stored = self.aspects.get_mut(aid).ok_or("unknown_aspect")?;
            let n = stored
                .free
                .get_mut(actor)
                .filter(|n| **n > 0)
                .ok_or("no_free_invoke")?;
            *n -= 1;
            if stored.boost {
                stored.active = false;
            }
        } else {
            let roll_key = if defense {
                format!("opposition.{}", c.zone_index)
            } else {
                "actor".to_string()
            };
            if asp.boost || !c.paid.insert((roll_key, aid.to_owned())) {
                return Err("aspect_already_invoked".into());
            }
            self.pay(actor, 1)?;
            let target = if defense {
                Some(c.actor.as_str())
            } else {
                c.opponent.as_deref()
            };
            if target == Some(asp.owner.as_str()) && asp.owner != actor {
                let owner = self.actors.get_mut(&asp.owner).ok_or("unknown_actor")?;
                owner.pending_income += 1;
            }
        }
        match optional(a, "mode", "add") {
            "add" => {
                if defense {
                    c.opposition += 2
                } else {
                    c.total += 2
                }
            }
            "reroll" => {
                let (dice, total) = if defense {
                    (&mut c.opposition_dice, &mut c.opposition)
                } else {
                    (&mut c.dice, &mut c.total)
                };
                if dice.len() != 4 {
                    return Err("no_dice_to_reroll".into());
                }
                let prev: i32 = dice.iter().sum();
                *dice = four(rng);
                *total += dice.iter().sum::<i32>() - prev;
            }
            _ => return Err("invalid_invoke_mode".into()),
        }
        let result = c.snapshot();
        self.pending = Some(c);
        Ok(result)
    }
    pub(super) fn share_invoke(&mut self, a: &Value) -> FateResult<Value> {
        let sender = optional(a, "actor", PLAYER);
        let to = field(a, "to")?;
        if sender == to {
            return Err("same_recipient".into());
        }
        self.actor(to)?;
        if sender != "gm" {
            self.actor(sender)?;
        }
        let aspect = self
            .aspects
            .get_mut(field(a, "aspect_id")?)
            .filter(|s| s.active && s.visible(sender))
            .ok_or("unknown_aspect")?;
        let available = aspect
            .free
            .get_mut(sender)
            .filter(|n| **n > 0)
            .ok_or("no_free_invoke")?;
        *available -= 1;
        *aspect.free.entry(to.into()).or_default() += 1;
        aspect.readers.insert(to.into());
        Ok(json!({"shared_with":to}))
    }
    fn create_benefit(&mut self, c: &Check, who: &str, boost: bool, count: u32) -> String {
        let id = format!(
            "{}.{}.{}.{}",
            if boost { "boost" } else { "aspect" },
            c.id,
            c.zone_index,
            who
        );
        let label = if boost {
            "Мгновенное преимущество"
        } else {
            &c.aspect_label
        };
        let mut readers = BTreeSet::from([c.actor.clone(), who.to_owned()]);
        readers.extend(c.opponent.iter().cloned());
        self.aspects.insert(
            id.clone(),
            Aspect {
                label: label.into(),
                owner: if boost {
                    who.into()
                } else {
                    c.aspect_owner.clone()
                },
                kind: if boost {
                    "boost".into()
                } else {
                    "situation".into()
                },
                readers,
                free: BTreeMap::from([(who.into(), count)]),
                active: true,
                boost,
            },
        );
        id
    }
    fn advantage_result(&mut self, c: &Check, delta: i32, choice: &str) -> FateResult<Value> {
        let enemy = c.opponent.as_deref().unwrap_or("gm");
        if let Some(id) = &c.existing {
            if delta == 0 && c.hidden {
                return Ok(json!(self.create_benefit(c, &c.actor, true, 1)));
            }
            if delta < 0 && c.hidden && choice != "reveal" {
                return Ok(Value::Null);
            }
            let asp = self
                .aspects
                .get_mut(id)
                .filter(|x| x.active)
                .ok_or("aspect_expired")?;
            if c.hidden {
                asp.readers.insert(c.actor.clone());
            }
            let owner = if delta < 0 { enemy } else { &c.actor };
            *asp.free.entry(owner.into()).or_default() += if delta >= 3 { 2 } else { 1 };
            return Ok(json!(id));
        }
        if delta < 0 && choice != "cost" {
            return Ok(Value::Null);
        }
        if delta == 0 {
            return Ok(json!(self.create_benefit(c, &c.actor, true, 1)));
        }
        Ok(json!(self.create_benefit(
            c,
            if delta < 0 { enemy } else { &c.actor },
            false,
            if delta >= 3 { 2 } else { 1 }
        )))
    }
    pub(super) fn conclude(&mut self, a: &Value) -> FateResult<Value> {
        self.check_id(a)?;
        let mut c = self.pending.take().ok_or("no_pending_check")?;
        if c.stage != "rolled" {
            return Err("not_rolled".into());
        }
        let delta = c.total - c.opposition;
        let requested = optional(a, "choice", "default");
        if a.get("_source").and_then(Value::as_str) == Some("player")
            && !self.player_conclude_choices(&c).contains(&requested)
        {
            return Err("unavailable_outcome_choice".into());
        }
        let choice = if c.reveal_on_failure
            && c.opponent.as_deref() != Some(PLAYER)
            && delta < 0
            && c.hidden
            && c.action == "create_advantage"
            && requested == "default"
        {
            "reveal"
        } else {
            requested
        };
        if !matches!(
            choice,
            "default" | "cost" | "boost" | "reveal" | "reduce_hit"
        ) {
            return Err("invalid_outcome_choice".into());
        }
        let mut benefit = Value::Null;
        let mut achieved = delta > 0;
        let mut price = None;
        if c.action == "create_advantage" {
            benefit = self.advantage_result(&c, delta, choice)?;
            achieved = !benefit.is_null()
                && (delta > 0
                    || (delta < 0 && choice == "cost")
                    || (delta == 0 && c.existing.is_some() && !c.hidden));
        }
        if c.action == "overcome" {
            if delta <= 0 && choice == "cost" {
                let agreed = if delta == 0 {
                    c.minor_cost.as_ref()
                } else {
                    c.major_cost.as_ref()
                }
                .ok_or("no_offered_price")?;
                if a.get("price")
                    .is_some_and(|p| p.as_str() != Some(agreed.as_str()))
                {
                    return Err("unoffered_price".into());
                }
                price = Some(agreed.clone());
                achieved = true;
            }
            if delta >= 3 || delta == 0 && !achieved {
                benefit = json!(self.create_benefit(&c, &c.actor, true, 1));
            }
        }
        if c.action == "attack" {
            if delta == 0 || delta >= 3 && choice == "reduce_hit" {
                benefit = json!(self.create_benefit(&c, &c.actor, true, 1));
            }
            c.hit = (delta
                - if delta >= 3 && choice == "reduce_hit" {
                    1
                } else {
                    0
                })
            .max(0);
        }
        if delta <= -3 {
            if let Some(def) = c.opponent.as_deref() {
                let id = self.create_benefit(&c, def, true, 1);
                benefit = json!(id);
            }
        }
        if achieved {
            if let Some((actor, slot)) = &c.recovery {
                self.start_recovery(actor, slot)?;
            }
        }
        self.record(
            a,
            "check",
            &c.actor,
            &c.intent,
            BTreeSet::from_iter(std::iter::once(c.actor.clone()).chain(c.opponent.iter().cloned())),
        )?;
        let result = if delta < 0 {
            "failure"
        } else if delta == 0 {
            "tie"
        } else if delta < 3 {
            "success"
        } else {
            "success_with_style"
        };
        c.next = a
            .get("next_actor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let (Some(next), Some(conflict)) = (&c.next, &self.conflict) {
            if !conflict.can_follow(&c.actor, next) {
                return Err("invalid_next_actor".into());
            }
        }
        let hit = c.hit;
        if c.task.is_some() {
            self.finish_task_check(a, &c, achieved)?;
        }
        let stage = if c.hit > 0 {
            c.stage = "harm".into();
            self.pending = Some(c);
            "harm"
        } else {
            self.end_target(c)?
        };
        Ok(
            json!({"stage":stage,"outcome":result,"shifts":delta,"hit":hit,"achieved":achieved,"benefit_id":benefit,"price":price}),
        )
    }
}
