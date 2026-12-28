use super::{
    progression::Activity,
    sheet::{skill_name, SkillType},
    NarrativeState, Power, Receipt, Result,
};
use crate::{canon::Scope, wallet::Wallet, World};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, num::NonZeroU32};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    days: u32,
    reason: String,
    #[serde(default)]
    work_minutes: u32,
    #[serde(default)]
    income: Wallet,
    #[serde(default)]
    expenses: Wallet,
    #[serde(default)]
    training: Vec<Drill>,
    ammo: Option<Ammo>,
    stop_at: Option<Appointment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Appointment {
    day: i64,
    hour: i64,
    minute: i64,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ammo {
    id: String,
    quantity: NonZeroU32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Drill {
    skill: String,
    combine_with: Option<Vec<String>>,
    skill_type: Option<SkillType>,
    minutes: NonZeroU32,
    #[serde(default)]
    with_teacher: bool,
    spell_power: Option<Power>,
    casts: Option<NonZeroU32>,
    exertion: Option<Power>,
    repetitions: Option<NonZeroU32>,
}

struct Exercise {
    key: String,
    discovered: bool,
    end_offset: u64,
    cost: Value,
    minutes: NonZeroU32,
    with_teacher: bool,
    spent: u64,
    result: Value,
}

impl NarrativeState {
    fn schedule(&mut self, plan: &Plan, day: u64, days: u32, turn: u64) -> Result<Vec<Exercise>> {
        let mut offset = u64::from(plan.work_minutes);
        let mut keys = BTreeSet::new();
        let mut schedule = Vec::new();
        for drill in &plan.training {
            if !skill_name(&drill.skill) {
                return Err("invalid skill name".into());
            }
            let hero = self.actors.get_mut("player").unwrap();
            let mut discovered = false;
            let key = if let Some(others) = &drill.combine_with {
                let key = hero.blend(&drill.skill, others)?;
                discovered = hero.discover(&key);
                key
            } else {
                hero.skill_key(&drill.skill)
            };
            hero.check_school(&key, drill.skill_type, drill.spell_power)?;
            if !keys.insert(key.clone()) {
                return Err(format!(
                    "combine daily training for {key} into one exercise"
                ));
            }
            match (hero.skill_types.get(&key), drill.skill_type) {
                (Some(known), Some(kind)) if *known != kind => {
                    return Err(format!("keep the established skill_type for {key}"));
                }
                (None, None) => return Err(format!("supply skill_type for {key}")),
                (None, Some(kind)) => {
                    hero.skills.entry(key.clone()).or_default();
                    hero.skill_types.insert(key.clone(), kind);
                }
                _ => {}
            }
            let prior = self.training_minutes(&key, turn);
            let minutes = drill
                .minutes
                .get()
                .checked_mul(days)
                .and_then(|n| n.checked_add(prior))
                .and_then(NonZeroU32::new)
                .ok_or("training duration overflow")?;
            offset += u64::from(drill.minutes.get());
            let mut cost = json!({
                "skill": if drill.combine_with.is_some() { &key } else { &drill.skill }, "training_minutes": u64::from(prior) + u64::from(drill.minutes.get()),
                "spell_power": drill.spell_power, "casts": drill.casts,
                "exertion": drill.exertion, "repetitions": drill.repetitions
            });
            cost.as_object_mut()
                .unwrap()
                .retain(|_, value| !value.is_null());
            schedule.push(Exercise {
                key,
                discovered,
                end_offset: offset,
                cost,
                minutes,
                with_teacher: drill.with_teacher,
                spent: 0,
                result: json!({"active_minutes": minutes.get() - prior}),
            });
        }
        if offset > day {
            return Err(format!(
                "work and training total {offset} minutes per day, only {day} available"
            ));
        }
        Ok(schedule)
    }
}

impl World {
    fn downtime_end(&self, end: i64, stop: Option<&Appointment>) -> Result<(i64, Option<Value>)> {
        let mut limit = end;
        let mut interruption = None;
        if let Some(stop) = stop {
            let hours = self.time.hours_per_day.max(1);
            let minutes = self.time.minutes_per_hour.max(1);
            if stop.day < 1
                || !(0..hours).contains(&stop.hour)
                || !(0..minutes).contains(&stop.minute)
                || !super::prose(&stop.reason)
            {
                return Err("invalid appointment date or reason".into());
            }
            limit = (stop.day - 1)
                .checked_mul(hours)
                .and_then(|h| h.checked_add(stop.hour))
                .and_then(|h| h.checked_mul(minutes))
                .and_then(|m| m.checked_add(stop.minute))
                .filter(|t| *t > self.time.absolute_minutes && *t <= end)
                .ok_or("stop_at must be a future appointment within this skip")?;
            interruption = Some(json!({"appointment":stop.reason}));
        }
        let canon = &self.world_canon;
        let next = canon
            .event_log
            .events
            .iter()
            .filter(|e| {
                e.scheduled && e.due_minutes <= limit && !canon.event_log.is_resolved(&e.event_id)
            })
            .filter(|e| {
                e.scope == Scope::Player
                    || e.actors.iter().any(|a| a == "player")
                    || (e.scope.visible_to_player()
                        && !e.place_id.is_empty()
                        && e.place_id == canon.player_place_id)
            })
            .min_by_key(|e| (e.due_minutes, e.seq));
        Ok(match next {
            Some(e) => (
                e.due_minutes.max(self.time.absolute_minutes).max(0),
                Some(json!({
                    "event_id":e.event_id, "kind":e.kind, "player_visible":e.scope.visible_to_player()
                })),
            ),
            None => (limit, interruption),
        })
    }

    pub fn resolve_downtime(&mut self, args: &Value, turn: u64) -> Result<Value> {
        let state = self
            .narrative
            .as_ref()
            .ok_or("campaign does not use Narrative")?;
        let id = format!("downtime:{turn}");
        if let Some(receipt) = state.receipts.get(&id) {
            if receipt.args != *args {
                return Err("downtime already committed this turn; do not repeat it".into());
            }
            let mut result = receipt.result.clone();
            result["replayed"] = json!(true);
            return Ok(result);
        }
        let plan: Plan = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
        if !(1..=366).contains(&plan.days)
            || !super::prose(&plan.reason)
            || plan.training.len() > 16
        {
            return Err("supply 1 to 366 days, a short reason and up to 16 skills".into());
        }
        if plan.work_minutes == 0 && !plan.income.is_empty() {
            return Err("daily earnings require work_minutes".into());
        }
        if self.world_canon.active_journey.is_some() || state.is_taken_out("player") {
            return Err("cannot start a routine while traveling or taken out".into());
        }
        if !state.exchange_view(self, "gm").is_empty() {
            return Err("resolve the threat or disengage before starting downtime".into());
        }
        let start = self.time.absolute_minutes.max(0);
        let day = self
            .time
            .minutes_per_hour
            .max(1)
            .checked_mul(self.time.hours_per_day.max(1))
            .ok_or("invalid calendar")?;
        let requested = day
            .checked_mul(i64::from(plan.days))
            .and_then(|n| start.checked_add(n))
            .filter(|n| *n < i64::MAX)
            .ok_or("clock overflow")?;
        let (end, interruption) = self.downtime_end(requested, plan.stop_at.as_ref())?;
        let elapsed = end - start;
        let days = (elapsed / day) as u32;
        let mut next = state.clone();
        next.revision = state.revision.checked_add(1).ok_or("revision overflow")?;
        let mut schedule = if days == 0 {
            Vec::new()
        } else {
            next.schedule(&plan, day as u64, days, turn)?
        };
        let ammo = match plan.ammo {
            Some(lot) if days > 0 => {
                let request = serde_json::from_value(json!({
                    "id":lot.id, "quantity":u64::from(lot.quantity.get()) * u64::from(days)
                }))
                .map_err(|e| e.to_string())?;
                Some(self.prepare_ammunition(request)?)
            }
            _ => None,
        };
        let before = self.player_character.wallet;
        let mut balance = before;
        let mut earned = Wallet::default();
        let mut paid = Wallet::default();
        next.sync_resources(self);
        for d in 0..days {
            balance = balance
                .receive(plan.income)?
                .spend(plan.expenses)
                .map_err(|e| format!("day {}: {e}", d + 1))?;
            earned = earned.receive(plan.income)?;
            paid = paid.receive(plan.expenses)?;
            for exercise in &mut schedule {
                let at = start as u64 + u64::from(d) * day as u64 + exercise.end_offset;
                let charges = next
                    .prepare_costs(at, "practice", &mut exercise.cost.clone(), turn)
                    .map_err(|e| format!("day {}, {}: {e}", d + 1, exercise.key))?;
                exercise.spent = exercise
                    .spent
                    .checked_add(charges.spent())
                    .ok_or("cost overflow")?;
                next.commit_charges(charges, &mut exercise.result);
            }
        }

        let time = self.advance_time(&json!(elapsed), &plan.reason)?;
        if elapsed > 0 {
            next.clear_concentration();
        }
        self.player_character.wallet = balance;
        if balance != before || ammo.is_some() {
            self.player_character.card_revision += 1;
        }
        let ammunition = ammo.map(|spend| self.spend_ammunition(spend));
        next.sync_resources(self);
        let mut training = Vec::new();
        for mut exercise in schedule {
            let activity = Activity {
                minutes: Some(exercise.minutes),
                with_teacher: exercise.with_teacher,
                challenge: false,
                spent: exercise.spent,
            };
            next.credit(self, &exercise.key, turn, activity, &mut exercise.result);
            if exercise.discovered {
                exercise.result["practice"]["discovered"] = json!(true);
            }
            exercise.result["revision"] = json!(next.revision);
            training.push(exercise.result);
        }
        let result = json!({
            "ok":true, "days_completed":days, "interruption":interruption, "time":time,
            "work_minutes":u64::from(plan.work_minutes) * u64::from(days),
            "income":earned,"expenses":paid,"wallet":balance,"ammo":ammunition,
            "resources":next.resource_view(self, "gm"),"training":training, "revision":next.revision,
        });
        next.receipts.insert(
            id,
            Receipt {
                op: "resolve_downtime".into(),
                args: args.clone(),
                result: result.clone(),
            },
        );
        self.narrative = Some(next);
        Ok(result)
    }
}
