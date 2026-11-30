use super::rolls::Check;
use super::*;

impl FateState {
    pub(super) fn open_zone(&mut self, a: &Value, rng: &mut MersenneTwister) -> FateResult<Value> {
        self.require_idle()?;
        let actor = optional(a, "actor", PLAYER);
        let zone = field(a, "zone")?;
        let stunt = field(a, "stunt")?;
        if !self
            .actor(actor)?
            .stunts
            .iter()
            .any(|s| s.name == stunt && s.zone_attack)
        {
            return Err("zone_attack_stunt_required".into());
        }
        let conflict = self
            .conflict
            .as_ref()
            .ok_or("zone_attack_requires_conflict")?;
        let targets: Vec<String> = conflict
            .participants
            .iter()
            .filter(|id| {
                !conflict.out.contains(*id) && conflict.zones.get(*id).is_some_and(|z| z == zone)
            })
            .cloned()
            .collect();
        if targets.is_empty() {
            return Err("empty_zone".into());
        }
        if let Some(selected) = a.get("targets") {
            let targets_set = targets.iter().map(String::as_str).collect::<BTreeSet<_>>();
            let selected_set = selected
                .as_array()
                .ok_or("invalid_targets")?
                .iter()
                .map(|v| v.as_str().ok_or("invalid_target"))
                .collect::<Result<BTreeSet<_>, _>>()?;
            if selected_set != targets_set {
                return Err("zone_must_include_all_targets".into());
            }
        }
        let mut args = a.clone();
        args["action"] = json!("attack");
        args["opponent"] = json!(targets[0]);
        self.open_single(&args, rng, true)?;
        let c = self.pending.as_mut().ok_or("no_pending_check")?;
        c.zone_targets = targets;
        if c.player_involved() {
            Ok(c.snapshot())
        } else {
            self.roll(rng)
        }
    }

    pub(super) fn end_target(&mut self, mut c: Check) -> FateResult<&'static str> {
        if let Some(id) = c.zone_targets.get(c.zone_index + 1).cloned() {
            let (dice, effort) = c.zone_defenses.remove(&id).ok_or("missing_zone_defense")?;
            c.zone_index += 1;
            c.opponent = Some(id);
            c.opposition_dice = dice;
            c.opposition = effort;
            c.hit = 0;
            c.gm_passed = false;
            c.player_choice = None;
            c.stage = "rolled".into();
            self.pending = Some(c);
            return Ok("rolled");
        }
        if let Some(conflict) = &mut self.conflict {
            conflict.acted.extend(c.helpers.iter().cloned());
        }
        let next = c.next.as_deref().filter(|id| {
            self.conflict
                .as_ref()
                .is_some_and(|conflict| conflict.can_follow(&c.actor, id))
        });
        self.finish_turn(&c.actor, next)?;
        Ok("resolved")
    }

    pub(super) fn move_zone(&mut self, a: &Value) -> FateResult<Value> {
        self.require_idle()?;
        let id = field(a, "actor")?;
        let zone = field(a, "zone")?;
        let c = self.conflict.as_mut().ok_or("no_conflict")?;
        c.check_turn(id, None)?;
        if c.zones.get(id).is_some_and(|z| z == zone) {
            return Err("already_in_zone".into());
        }
        if !c.moved.insert(id.into()) {
            return Err("already_moved_this_exchange".into());
        }
        c.zones.insert(id.into(), zone.into());
        Ok(json!({"actor":id,"zone":zone}))
    }
}
