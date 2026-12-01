use super::actors::{Consequence, Stunt};
use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Conflict {
    pub participants: Vec<String>,
    pub sides: BTreeMap<String, String>,
    pub current: String,
    pub goal: String,
    #[serde(default)]
    pub zones: BTreeMap<String, String>,
    pub acted: BTreeSet<String>,
    pub out: BTreeSet<String>,
    pub costs: BTreeMap<String, i32>,
    pub awards: BTreeMap<String, i32>,
    pub exchange: u32,
    #[serde(default)]
    pub moved: BTreeSet<String>,
}
impl Conflict {
    pub(super) fn can_follow(&self, actor: &str, id: &str) -> bool {
        if self.out.contains(id) || !self.sides.contains_key(id) {
            return false;
        }
        let fresh =
            |key: &String| key != actor && !self.out.contains(key) && !self.acted.contains(key);
        !self.participants.iter().any(fresh) || (id != actor && !self.acted.contains(id))
    }
    pub(super) fn check_turn(&self, actor: &str, opponent: Option<&str>) -> FateResult<()> {
        if self.current != actor || self.out.contains(actor) {
            return Err("not_actor_turn".into());
        }
        if opponent
            .is_some_and(|id| !self.participants.iter().any(|a| a == id) || self.out.contains(id))
        {
            return Err("invalid_opponent".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Compel {
    pub id: String,
    pub actor: String,
    pub reason: String,
    pub aspect_id: String,
    #[serde(default)]
    pub ends_scene: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Advancement {
    pub id: String,
    pub breakthrough: bool,
}

impl FateState {
    pub(crate) fn encounter_defeat_pending(&self, id: &str) -> bool {
        self.conflict
            .as_ref()
            .is_some_and(|c| c.sides.contains_key(id) && !c.out.contains(id))
            || self.compel.as_ref().is_some_and(|c| c.actor == id)
            || self.pending.as_ref().is_some_and(|c| {
                c.actor == id
                    || c.opponent.as_deref() == Some(id)
                    || c.helpers.iter().any(|actor| actor == id)
                    || c.zone_targets
                        .iter()
                        .skip(c.zone_index)
                        .any(|actor| actor == id)
            })
    }

    pub(super) fn begin_conflict(&mut self, a: &Value) -> FateResult<Value> {
        self.require_idle()?;
        if self.conflict.is_some() {
            return Err("conflict_already_open".into());
        }
        let mut participants = Vec::new();
        let mut sides = BTreeMap::new();
        let mut zones = BTreeMap::new();
        for p in a
            .get("participants")
            .and_then(Value::as_array)
            .ok_or("missing_participants")?
        {
            let id = p
                .as_str()
                .or_else(|| p.get("id").and_then(Value::as_str))
                .ok_or("invalid_participant")?;
            self.actor(id)?;
            if participants.iter().any(|v| v == id) {
                return Err("duplicate_participant".into());
            }
            participants.push(id.to_owned());
            sides.insert(
                id.to_owned(),
                optional(
                    p,
                    "side",
                    if id == PLAYER { "player" } else { "opposition" },
                )
                .to_owned(),
            );
            zones.insert(id.into(), optional(p, "zone", "scene").into());
        }
        if sides.values().collect::<BTreeSet<_>>().len() < 2 {
            return Err("conflict_needs_two_sides".into());
        }
        let first = optional(a, "first", &participants[0]);
        if !sides.contains_key(first) {
            return Err("invalid_first_actor".into());
        }
        self.conflict = Some(Conflict {
            current: first.into(),
            goal: field(a, "goal")?.into(),
            participants,
            sides,
            zones,
            acted: BTreeSet::new(),
            out: BTreeSet::new(),
            costs: BTreeMap::new(),
            awards: BTreeMap::new(),
            exchange: 1,
            moved: BTreeSet::new(),
        });
        Ok(json!({"conflict":self.conflict}))
    }
    pub(super) fn finish_turn(&mut self, actor: &str, next: Option<&str>) -> FateResult<()> {
        let Some(c) = &mut self.conflict else {
            return Ok(());
        };
        c.acted.insert(actor.into());
        if c.participants
            .iter()
            .all(|id| c.out.contains(id) || c.acted.contains(id))
        {
            c.acted.clear();
            c.moved.clear();
            c.exchange += 1;
        }
        let available: Vec<_> = c
            .participants
            .iter()
            .filter(|id| !c.out.contains(*id) && !c.acted.contains(*id))
            .collect();
        c.current = match next {
            Some(id) if available.iter().any(|x| x.as_str() == id) => id.into(),
            Some(_) => return Err("invalid_next_actor".into()),
            None => available
                .first()
                .map(|s| s.to_string())
                .ok_or("no_next_actor")?,
        };
        Ok(())
    }
    fn remove_contender(&mut self, id: &str) -> FateResult<()> {
        let c = self.conflict.as_mut().ok_or("no_conflict")?;
        if !c.sides.contains_key(id) || !c.out.insert(id.into()) {
            return Err("not_in_conflict".into());
        }
        let remaining = c
            .sides
            .iter()
            .filter(|(k, _)| !c.out.contains(*k))
            .map(|(_, v)| v)
            .collect::<BTreeSet<_>>();
        if remaining.len() <= 1 {
            let awards = self.conflict.take().ok_or("no_conflict")?.awards;
            for (actor, value) in awards {
                if actor == PLAYER {
                    self.actors.get_mut(PLAYER).ok_or("unknown_actor")?.points += value
                } else {
                    *self.npc_carry.entry(actor).or_default() += value
                }
            }
        }
        Ok(())
    }
    pub(super) fn absorb(&mut self, a: &Value) -> FateResult<Value> {
        self.check_id(a)?;
        let c = self.pending.take().ok_or("no_pending_check")?;
        if c.stage != "harm" {
            return Err("no_hit".into());
        }
        let target = c.opponent.as_deref().ok_or("no_defender")?;
        let out = a.get("taken_out").and_then(Value::as_bool) == Some(true);
        if out {
            if self.conflict.is_some() {
                self.remove_contender(target)?;
            }
            self.record(
                a,
                "taken_out",
                target,
                optional(a, "terms", "taken_out"),
                BTreeSet::from([c.actor.clone(), target.into()]),
            )?;
        } else {
            let actor = self.actors.get_mut(target).ok_or("unknown_actor")?;
            let spent = if a.get("stress").is_some() {
                number(a, "stress", 0, c.hit)?
            } else {
                0
            };
            let max = actor.capacity(&c.track)?;
            let used = if c.track == "physical" {
                &mut actor.physical
            } else {
                &mut actor.mental
            };
            if *used + spent > max {
                return Err("stress_full".into());
            }
            *used += spent;
            let mut covered = spent;
            if let Some(losses) = a.get("consequences") {
                for v in losses.as_array().ok_or("invalid_consequences")? {
                    if actor.minor || covered >= c.hit {
                        return Err("unavailable_consequence".into());
                    }
                    let slot = field(v, "severity")?;
                    let label = field(v, "name")?;
                    let shifts = match slot {
                        "mild" => 2,
                        "moderate" => 4,
                        "severe" => 6,
                        "physical_mild"
                            if c.track == "physical" && actor.skill("Physique")? >= 5 =>
                        {
                            2
                        }
                        "mental_mild" if c.track == "mental" && actor.skill("Will")? >= 5 => 2,
                        _ => return Err("invalid_severity".into()),
                    };
                    if actor.consequences.contains_key(slot) {
                        return Err("consequence_occupied".into());
                    }
                    let aid = format!("consequence.{}.{}.{}", c.id, c.zone_index, slot);
                    self.aspects.insert(
                        aid.clone(),
                        Aspect {
                            label: label.into(),
                            owner: target.into(),
                            kind: "consequence".into(),
                            readers: BTreeSet::from([c.actor.clone(), target.into()]),
                            free: BTreeMap::from([(c.actor.clone(), 1)]),
                            active: true,
                            boost: false,
                        },
                    );
                    actor.consequences.insert(
                        slot.into(),
                        Consequence {
                            label: label.into(),
                            shifts,
                            track: c.track.clone(),
                            aspect_id: aid,
                            recovering: false,
                            treated_scene: 0,
                            treated_session: 0,
                        },
                    );
                    if let Some(conflict) = &mut self.conflict {
                        *conflict.costs.entry(target.into()).or_default() += 1;
                    }
                    covered += shifts;
                }
            }
            if covered < c.hit {
                return Err("hit_not_fully_absorbed".into());
            }
        }
        let target = target.to_owned();
        let hit = c.hit;
        let stage = self.end_target(c)?;
        Ok(json!({"stage":stage,"taken_out":out,"actor":target,"hit":hit}))
    }
    pub(super) fn concede(&mut self, a: &Value) -> FateResult<Value> {
        if self.compel.is_some()
            || self
                .pending
                .as_ref()
                .is_some_and(|c| c.stage != "before_roll")
        {
            return Err("concession_must_precede_roll".into());
        }
        let actor = optional(a, "actor", PLAYER);
        let terms = field(a, "terms")?;
        let conflict = self.conflict.as_mut().ok_or("no_conflict")?;
        let due = 1 + conflict.costs.get(actor).copied().unwrap_or_default();
        let was_current = conflict.current == actor;
        conflict.awards.insert(actor.into(), due);
        self.remove_contender(actor)?;
        if self.conflict.is_none()
            || self.pending.as_ref().is_some_and(|c| {
                c.actor == actor
                    || c.opponent.as_deref() == Some(actor)
                    || c.zone_targets.iter().any(|id| id == actor)
            })
        {
            self.pending = None;
        }
        if was_current {
            self.finish_turn(actor, None)?;
        }
        self.record(
            a,
            "concession",
            actor,
            terms,
            BTreeSet::from(["public".into()]),
        )?;
        Ok(json!({"conceded":actor,"award":due,"conflict_over":self.conflict.is_none()}))
    }
    pub(super) fn offer_compel(&mut self, a: &Value) -> FateResult<Value> {
        self.require_idle()?;
        let actor = optional(a, "actor", PLAYER);
        self.actor(actor)?;
        let aid = field(a, "aspect_id")?;
        if !self
            .aspects
            .get(aid)
            .is_some_and(|x| x.active && !x.boost && x.visible(actor))
        {
            return Err("unknown_aspect".into());
        }
        self.compel = Some(Compel {
            id: field(a, "request_id")?.into(),
            actor: actor.into(),
            reason: field(a, "reason")?.into(),
            aspect_id: aid.into(),
            ends_scene: a
                .get("ends_scene")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
        Ok(json!({"compel":self.compel}))
    }
    pub(super) fn answer_compel(&mut self, a: &Value) -> FateResult<Value> {
        let c = self.compel.take().ok_or("no_compel")?;
        if field(a, "id")? != c.id {
            return Err("stale_compel".into());
        }
        let answer = field(a, "answer")?;
        match answer {
            "accept" => {
                if c.actor == PLAYER {
                    self.actors.get_mut(PLAYER).ok_or("unknown_actor")?.points += 1
                } else {
                    if c.ends_scene {
                        self.gm_carry += 1;
                    } else {
                        self.gm_points += 1;
                    }
                }
                self.record(
                    a,
                    "compel",
                    &c.actor,
                    &c.reason,
                    BTreeSet::from([c.actor.clone()]),
                )?;
            }
            "refuse" => self.pay(&c.actor, 1)?,
            "withdraw" => {}
            _ => return Err("invalid_compel_answer".into()),
        }
        Ok(json!({"answer":answer,"compel_id":c.id}))
    }
    pub(super) fn end_scene(&mut self, a: &Value) -> FateResult<Value> {
        self.require_idle()?;
        if self.conflict.is_some() {
            return Err("conflict_active".into());
        }
        if a.get("scene").and_then(Value::as_u64) != Some(self.scene) {
            return Err("stale_scene".into());
        }
        field(a, "reason")?;
        for asp in self.aspects.values_mut() {
            if asp.boost || asp.kind == "situation" {
                asp.active = false;
            }
        }
        for (id, actor) in &mut self.actors {
            actor.physical = 0;
            actor.mental = 0;
            if id == PLAYER {
                actor.points += actor.pending_income;
            } else {
                *self.npc_carry.entry(id.clone()).or_default() += actor.pending_income;
            }
            actor.pending_income = 0;
            actor.consequences.retain(|_, c| {
                let clear = c.recovering && c.shifts == 2 && c.treated_scene < self.scene;
                if clear {
                    if let Some(asp) = self.aspects.get_mut(&c.aspect_id) {
                        asp.active = false;
                    }
                }
                !clear
            });
        }
        self.scene += 1;
        self.gm_points = 1 + self.gm_carry;
        self.gm_carry = 0;
        if let Some(npcs) = a.get("next_npcs") {
            for id in npcs.as_array().ok_or("invalid_next_npcs")? {
                let id = id.as_str().ok_or("invalid_npc")?;
                self.actor(id)?;
                self.gm_points += self.npc_carry.remove(id).unwrap_or_default();
            }
        }
        Ok(json!({"scene":self.scene}))
    }
    pub(super) fn end_session(&mut self, a: &Value) -> FateResult<Value> {
        if a.get("session").and_then(Value::as_u64) != Some(self.session) {
            return Err("stale_session".into());
        }
        self.end_scene(a)?;
        let breakthrough = a.get("breakthrough").and_then(Value::as_bool) == Some(true);
        for actor in self.actors.values_mut() {
            actor.consequences.retain(|_, c| {
                let clear = c.recovering
                    && (c.shifts == 4 && c.treated_session < self.session
                        || breakthrough && c.shifts >= 4);
                if clear {
                    if let Some(asp) = self.aspects.get_mut(&c.aspect_id) {
                        asp.active = false;
                    }
                }
                !clear
            });
        }
        self.session += 1;
        if breakthrough {
            self.arc += 1;
        }
        let actor = self.actors.get_mut(PLAYER).ok_or("unknown_actor")?;
        let refresh_reward = a.get("grant_refresh").and_then(Value::as_bool) == Some(true);
        let extra_skill = a.get("extra_skill").and_then(Value::as_bool) == Some(true);
        if (refresh_reward || extra_skill) && !breakthrough {
            return Err("rewards_require_breakthrough".into());
        }
        if refresh_reward {
            actor.refresh += 1;
        }
        actor.points = actor.points.max(actor.refresh);
        if breakthrough {
            actor.banked_skills += if extra_skill { 2 } else { 1 };
        }
        let award = Advancement {
            id: field(a, "request_id")?.into(),
            breakthrough,
        };
        self.advancement.push(award);
        Ok(
            json!({"scene":self.scene,"session":self.session,"arc":self.arc,"advancement":self.advancement}),
        )
    }
    pub(super) fn advance(&mut self, a: &Value) -> FateResult<Value> {
        self.require_idle()?;
        let idx = self
            .advancement
            .iter()
            .position(|v| a.get("id").and_then(Value::as_str) == Some(&v.id))
            .ok_or("unknown_milestone")?;
        let award = self.advancement.remove(idx);
        let actor = self.actors.get_mut(PLAYER).ok_or("unknown_actor")?;
        match optional(a, "choice", "skip") {
            "skip" => {}
            "swap" => {
                let l = field(a, "skill")?;
                let r = field(a, "other_skill")?;
                let lv = actor.skill(l)?;
                let rv = actor.skill(r)?;
                if (lv == 0 || rv == 0) && lv.max(rv) != 1 {
                    return Err("swap_requires_rated_skills".into());
                }
                let left = canonical_skill(actor, l);
                let right = canonical_skill(actor, r);
                actor.skills.insert(left, rv);
                actor.skills.insert(right, lv);
            }
            "rewrite_stunt" => {
                let name = field(a, "old_name")?;
                let new = Stunt::read(&a["stunt"])?;
                *actor
                    .stunts
                    .iter_mut()
                    .find(|x| x.name == name)
                    .ok_or("unknown_stunt")? = new;
            }
            "buy_stunt" => {
                if actor.stunts.len() >= 3 && actor.refresh <= 1 {
                    return Err("minimum_refresh".into());
                }
                let new = Stunt::read(&a["stunt"])?;
                if actor.stunts.iter().any(|s| s.name == new.name) {
                    return Err("duplicate_stunt".into());
                }
                if actor.stunts.len() >= 3 {
                    actor.refresh -= 1;
                }
                actor.stunts.push(new);
            }
            "rewrite_aspect" => {
                let id = field(a, "aspect_id")?;
                if !actor.aspects.iter().any(|x| x == id) {
                    return Err("not_character_aspect".into());
                }
                let asp = self.aspects.get_mut(id).ok_or("unknown_aspect")?;
                if !asp.visible(PLAYER) {
                    return Err("not_character_aspect".into());
                }
                if asp.kind == "concept" {
                    return Err("concept_requires_breakthrough".into());
                }
                asp.label = field(a, "name")?.into();
            }
            _ => return Err("unknown_advancement_choice".into()),
        }
        if let Some(name) = a.get("concept").and_then(Value::as_str) {
            if !award.breakthrough || name.trim().is_empty() {
                return Err("invalid_concept_change".into());
            }
            let aspect = actor
                .aspects
                .iter()
                .find(|id| {
                    self.aspects
                        .get(*id)
                        .is_some_and(|x| x.kind == "concept" && x.visible(PLAYER))
                })
                .ok_or("missing_concept")?;
            self.aspects.get_mut(aspect).ok_or("missing_concept")?.label = name.into();
        }
        if let Some(ranks) = a.get("improve") {
            let list = ranks.as_array().ok_or("invalid_skill_improvements")?;
            if list.len() > actor.banked_skills as usize {
                return Err("insufficient_skill_points".into());
            }
            for r in list {
                let s = r.as_str().ok_or("invalid_skill")?;
                let val = actor.skill(s)?;
                if val >= 8 {
                    return Err("skill_cap".into());
                }
                let skill = canonical_skill(actor, s);
                actor.skills.insert(skill, val + 1);
                actor.banked_skills -= 1;
            }
            if !actor.columns() {
                return Err("unsupported_skill_column".into());
            }
        }
        if let Some(treat) = a.get("begin_recovery") {
            if !award.breakthrough {
                return Err("requires_breakthrough".into());
            }
            for (slot, label) in treat.as_object().ok_or("invalid_consequences")? {
                let c = actor
                    .consequences
                    .get_mut(slot)
                    .filter(|c| c.shifts >= 4 && !c.recovering)
                    .ok_or("invalid_consequence")?;
                c.label = label
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("invalid_label")?
                    .into();
                c.recovering = true;
                c.treated_scene = self.scene;
                c.treated_session = self.session;
                self.aspects
                    .get_mut(&c.aspect_id)
                    .ok_or("unknown_aspect")?
                    .label = c.label.clone();
            }
        }
        actor.physical = actor.physical.min(actor.capacity("physical")?);
        actor.mental = actor.mental.min(actor.capacity("mental")?);
        Ok(json!({"applied":award.id}))
    }
    pub(super) fn recover_check(
        &mut self,
        a: &Value,
        rng: &mut MersenneTwister,
    ) -> FateResult<Value> {
        let target = field(a, "target")?;
        let slot = field(a, "severity")?;
        let actor = optional(a, "actor", PLAYER);
        let c = self
            .actor(target)?
            .consequences
            .get(slot)
            .filter(|c| !c.recovering)
            .ok_or("no_untreated_consequence")?;
        let mut args = a.clone();
        args["action"] = json!("overcome");
        args["difficulty"] = json!(c.shifts + if target == actor { 2 } else { 0 });
        args["skill"] = json!(if c.track == "mental" {
            "Empathy"
        } else {
            "Academics"
        });
        args.as_object_mut()
            .ok_or("invalid_args")?
            .remove("opponent");
        let value = self.open(&args, rng)?;
        self.pending
            .as_mut()
            .ok_or("missing_recovery_check")?
            .recovery = Some((target.into(), slot.into()));
        Ok(value)
    }
    pub(super) fn start_recovery(&mut self, actor: &str, slot: &str) -> FateResult<()> {
        let c = self
            .actors
            .get_mut(actor)
            .and_then(|a| a.consequences.get_mut(slot))
            .ok_or("unknown_consequence")?;
        c.recovering = true;
        c.treated_scene = self.scene;
        c.treated_session = self.session;
        c.label = format!("{} (восстановление)", c.label);
        self.aspects
            .get_mut(&c.aspect_id)
            .ok_or("unknown_aspect")?
            .label = c.label.clone();
        Ok(())
    }
}

fn canonical_skill(actor: &FateActor, name: &str) -> String {
    actor
        .skills
        .keys()
        .find(|s| s.eq_ignore_ascii_case(name))
        .cloned()
        .or_else(|| {
            super::actors::SKILLS
                .iter()
                .find(|s| s.eq_ignore_ascii_case(name))
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| name.into())
}
