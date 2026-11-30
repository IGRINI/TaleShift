use super::*;

impl FateState {
    pub(super) fn respond(&mut self, a: &Value, op: &str) -> FateResult<Value> {
        self.check_id(a)?;
        let c = self.pending.as_ref().ok_or("no_pending_check")?;
        let source = optional(a, "_source", "");
        if !matches!(c.stage.as_str(), "rolled" | "gm_response") {
            return Err("not_rolled".into());
        }
        if source.is_empty() || !c.player_involved() {
            return self.conclude(a);
        }
        if c.opponent.is_none() {
            if source == "player" {
                return self.conclude(a);
            }
            if op != "pass" {
                return Err("player_decision_required".into());
            }
            return Ok(c.snapshot());
        }
        if source == "player" {
            if c.stage != "rolled" {
                return Err("waiting_for_gm".into());
            }
            let choice = optional(a, "choice", "default");
            if !self.player_conclude_choices(c).contains(&choice) {
                return Err("unavailable_outcome_choice".into());
            }
            if choice == "cost" && c.action == "overcome" {
                let price = if c.total == c.opposition {
                    c.minor_cost.as_deref()
                } else {
                    c.major_cost.as_deref()
                };
                if price.is_none() || a.get("price").is_some_and(|p| p.as_str() != price) {
                    return Err("unoffered_price".into());
                }
            }
            if c.actor != PLAYER && a.get("next_actor").is_some() {
                return Err("next_actor_chosen_by_active_character".into());
            }
            if let (Some(next), Some(conflict)) =
                (a.get("next_actor").and_then(Value::as_str), &self.conflict)
            {
                if !conflict.can_follow(&c.actor, next) {
                    return Err("invalid_next_actor".into());
                }
            }
            if c.actor == PLAYER && c.gm_passed {
                return self.conclude(a);
            }
            let c = self.pending.as_mut().ok_or("no_pending_check")?;
            c.player_choice = Some(a.clone());
            c.stage = "gm_response".into();
            return Ok(c.snapshot());
        }
        if c.stage == "rolled" {
            if op != "pass" {
                return Err("player_decision_required".into());
            }
            let c = self.pending.as_mut().ok_or("no_pending_check")?;
            c.gm_passed = true;
            return Ok(c.snapshot());
        }
        let player_choice = c.player_choice.clone().ok_or("missing_player_decision")?;
        let payer = c.actor == PLAYER;
        let mut final_args = if payer {
            player_choice.clone()
        } else {
            a.clone()
        };
        if !payer && player_choice["choice"] == "reveal" {
            final_args["choice"] = json!("reveal");
        }
        if !payer
            && optional(&final_args, "choice", "default") == "reveal"
            && c.opponent.as_deref() == Some(PLAYER)
            && player_choice["choice"] != "reveal"
        {
            return Err("reveal_requires_defender".into());
        }
        final_args["request_id"] = a["request_id"].clone();
        let c = self.pending.as_mut().ok_or("no_pending_check")?;
        c.stage = "rolled".into();
        let mut result = self.conclude(&final_args)?;
        if payer {
            result["player_choice_id"] = player_choice["request_id"].clone();
        }
        Ok(result)
    }
}
