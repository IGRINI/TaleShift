use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    resources::Charges,
    sheet::{normalized, prose, token, Sheet, SkillType},
    NarrativeState, Outcome, Result,
};

const MAX_EFFECTS: usize = 4;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Shield,
    Hold,
    CombatTeleport,
    Volley,
    MassControl,
}

impl Kind {
    fn cost(self) -> u8 {
        match self {
            Self::Shield | Self::Hold | Self::CombatTeleport => 1,
            Self::Volley | Self::MassControl => 2,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request<'a> {
    kind: Kind,
    #[serde(default)]
    name: &'a str,
    #[serde(default)]
    sustain: bool,
}

impl<'a> Request<'a> {
    fn read(row: &'a Value) -> Result<Self> {
        if !row["kind"].is_string() {
            return Err("each concentration effect needs a kind".into());
        }
        let request =
            Self::deserialize(row).map_err(|e| format!("invalid concentration effect: {e}"))?;
        if (row.get("name").is_some() || request.sustain) && !token(request.name) {
            return Err("use a short public name for a sustained concentration effect".into());
        }
        Ok(request)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release<'a> {
    effect_id: &'a str,
    reason: &'a str,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Effect {
    id: String,
    kind: Kind,
    name: String,
    school: String,
    cost: u8,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Concentration {
    effects: Vec<Effect>,
}

#[derive(Default)]
pub(super) struct Plan {
    cost: u8,
    lasting: Vec<Effect>,
    required_outcomes: Option<[Outcome; 2]>,
}

fn magical(kind: SkillType) -> bool {
    matches!(kind, SkillType::Magical | SkillType::Hybrid)
}

fn casting_school(hero: &Sheet, school: &str) -> bool {
    hero.skills.contains_key(school)
        && hero.training(school).is_ok()
        && (hero.skill_types.get(school).copied().is_some_and(magical)
            || hero
                .techniques
                .iter()
                .any(|t| t.school == school && t.spell_power.is_some()))
}

fn capacity(hero: &Sheet) -> Option<u8> {
    let rank = hero
        .skill_types
        .iter()
        .filter(|(_, kind)| magical(**kind))
        .filter_map(|(skill, _)| hero.training(skill).ok())
        .max()
        .or_else(|| {
            hero.techniques
                .iter()
                .any(|t| t.spell_power.is_some())
                .then_some(0)
        })?;
    Some(match rank {
        0..=19 => 1,
        20..=49 => 2,
        50..=59 => 3,
        _ => 4,
    })
}

fn valid_id(id: &str, revision: u64) -> bool {
    let Some((created, slot)) = id.strip_prefix("focus_").and_then(|s| s.split_once('_')) else {
        return false;
    };
    let (Ok(created), Ok(slot)) = (created.parse::<u64>(), slot.parse::<usize>()) else {
        return false;
    };
    (1..=revision).contains(&created)
        && (1..=MAX_EFFECTS).contains(&slot)
        && id == format!("focus_{created}_{slot}")
}

impl Concentration {
    pub(super) fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    fn used(&self) -> u8 {
        self.effects.iter().map(|e| e.kind.cost()).sum()
    }

    fn validate(&self, hero: &Sheet, revision: u64) -> Result<()> {
        if self.effects.len() > MAX_EFFECTS || self.used() > capacity(hero).unwrap_or_default() {
            return Err("active effects exceed concentration capacity".into());
        }
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for e in &self.effects {
            if !valid_id(&e.id, revision)
                || !ids.insert(&e.id)
                || e.cost != e.kind.cost()
                || !token(&e.name)
                || e.name.trim() != e.name
                || !names.insert((&e.school, normalized(&e.name)))
            {
                return Err("invalid or duplicate concentration effect".into());
            }
            if !casting_school(hero, &e.school) {
                return Err("invalid concentration school".into());
            }
        }
        Ok(())
    }
}

impl NarrativeState {
    pub fn concentration_view(&self, reader: &str) -> Value {
        if !matches!(reader, "player" | "gm") {
            return Value::Null;
        }
        let Some(capacity) = capacity(&self.actors["player"]) else {
            return Value::Null;
        };
        let used = self.concentration.used();
        json!({"capacity":capacity, "used":used, "available":capacity - used,
            "effects":self.concentration.effects})
    }

    pub(super) fn validate_concentration(&self) -> Result<()> {
        if self.concentration.is_empty() {
            return Ok(());
        }
        if self.is_taken_out("player") {
            return Err("a player who is taken out cannot maintain concentration".into());
        }
        self.concentration
            .validate(&self.actors["player"], self.revision)
    }

    pub(crate) fn clear_concentration(&mut self) {
        self.concentration.effects.clear();
    }

    pub(super) fn release_concentration(&mut self, args: &Value) -> Result<Value> {
        let release = Release::deserialize(args).map_err(|e| e.to_string())?;
        if !prose(release.reason) {
            return Err("reason required to release concentration".into());
        }
        let index = self
            .concentration
            .effects
            .iter()
            .position(|e| e.id == release.effect_id)
            .ok_or("unknown concentration effect_id. Inspect the player's active effects.")?;
        self.concentration.effects.remove(index);
        Ok(json!({"released":release.effect_id, "concentration":self.concentration_view("gm")}))
    }

    fn simultaneous_effects(&self, rows: &[Value], school: &str, mut volley: bool) -> Result<Plan> {
        let mut plan = Plan::default();
        let mut names = BTreeSet::new();
        for (index, row) in rows.iter().enumerate() {
            let request = Request::read(row)?;
            let name = normalized(request.name);
            if !name.is_empty() && !names.insert(name.clone()) {
                return Err("duplicate concentration effect name".into());
            }
            if matches!(request.kind, Kind::Volley | Kind::MassControl) {
                volley = false;
            }
            let cost = request.kind.cost();
            plan.cost += cost;
            if !request.sustain {
                continue;
            }
            if self
                .concentration
                .effects
                .iter()
                .any(|e| e.school == school && normalized(&e.name) == name)
            {
                return Err("concentration effect already active. Release it first.".into());
            }
            plan.lasting.push(Effect {
                id: format!("focus_{}_{}", self.revision + 1, index + 1),
                kind: request.kind,
                name: request.name.trim().into(),
                school: school.into(),
                cost,
            });
        }
        if volley {
            plan.cost += Kind::Volley.cost();
        }
        Ok(plan)
    }

    pub(super) fn plan_concentration(
        &self,
        op: &str,
        args: &Value,
        charges: &Charges,
    ) -> Result<Plan> {
        if op == "classify_skill"
            && !self.concentration.is_empty()
            && args["actor"].as_str().unwrap_or("player") == "player"
        {
            let mut hero = self.actors["player"].clone();
            let key = hero.skill_key(super::text(args, "skill")?);
            let kind = SkillType::deserialize(&args["skill_type"]).map_err(|e| e.to_string())?;
            hero.skills.entry(key.clone()).or_default();
            hero.skill_types.insert(key, kind);
            self.concentration
                .validate(&hero, self.revision)
                .map_err(|_| {
                    "release the affected concentration before reclassifying this skill"
                })?;
        }
        if args.get("effect_id").is_some() && op != "release_concentration" {
            return Err("effect_id is only valid for release_concentration".into());
        }
        if args.get("concentration_cost").is_some() {
            return Err("the engine determines concentration_cost from each effect kind".into());
        }
        let effects = args.get("concentration");
        let Some((school, casts)) = charges
            .mana_cast
            .as_ref()
            .filter(|_| matches!(op, "resolve" | "use_skill"))
        else {
            if effects.is_some() {
                return Err(
                    "concentration requires a player resolve or use_skill with a mana cost".into(),
                );
            }
            return Ok(Plan::default());
        };
        let training = args["exchange"].as_str().is_none_or(|kind| kind == "other")
            && args["opponent"] != "player"
            && args["training_minutes"].as_u64().is_some_and(|n| n > 0)
            && args["focus"].as_str().is_some_and(token);
        let volley = op == "resolve" && args["opponent"].is_string() && *casts > 1 && !training;
        let rows: &[Value] = match effects {
            Some(effects) => effects
                .as_array()
                .filter(|rows| (1..=MAX_EFFECTS).contains(&rows.len()))
                .ok_or("concentration must list 1 to 4 simultaneous effects")?,
            None => &[],
        };
        let mut plan = self.simultaneous_effects(rows, school, volley)?;
        if plan.cost == 0 {
            return Ok(plan);
        }
        if self.is_taken_out("player") {
            return Err("a player who is taken out cannot concentrate".into());
        }
        let capacity = capacity(&self.actors["player"]).unwrap_or_default();
        let used = self.concentration.used();
        if used + plan.cost > capacity {
            let choice = if used == 0 {
                "Simplify the plan."
            } else {
                "Release an active effect with release_concentration or simplify the plan."
            };
            return Err(format!(
                "Insufficient concentration. {} of {capacity} available, {} required. {choice} No costs applied.",
                capacity - used, plan.cost
            ));
        }
        if op == "resolve" {
            plan.required_outcomes = Some(if args["opponent"] == "player" {
                [Outcome::Setback, Outcome::Failure]
            } else {
                [Outcome::Success, Outcome::Partial]
            });
        }
        Ok(plan)
    }

    pub(super) fn commit_concentration(&mut self, plan: Plan, result: &mut Value) {
        if self.concentration.is_empty() && plan.cost == 0 {
            return;
        }
        if self.is_taken_out("player") {
            self.clear_concentration();
        } else if plan.cost == 0 {
            return;
        } else if plan.required_outcomes.is_none_or(|accepted| {
            Outcome::deserialize(&result["outcome"]).is_ok_and(|o| accepted.contains(&o))
        }) {
            self.concentration.effects.extend(plan.lasting);
        }
        if plan.cost != 0 {
            result["concentration_cost"] = json!(plan.cost);
        }
        result["concentration"] = self.concentration_view("gm");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;

    fn mage(rank: u8) -> NarrativeState {
        NarrativeState::from_seed(&json!({"player_character":{
            "name":"Iris", "skills":{"air magic":rank, "fencing":70},
            "skill_types":{"air magic":"magical", "fencing":"physical"},
            "facts":[{"key":"gift","text":"Secret gift","readers":[],"mana":{"capacity_multiplier":10}}]
        }})).unwrap()
    }

    fn cast() -> Value {
        json!({"skill":"wind magic", "spell_power":"minor", "reason":"Control the wind"})
    }

    fn shield() -> Value {
        let mut args = cast();
        args["concentration"] = json!([{"kind":"shield","name":"Dome","sustain":true}]);
        args
    }

    fn prepare(state: &NarrativeState, op: &str, args: &Value) -> Result<Plan> {
        let charges = state.prepare_costs(0, op, &mut args.clone(), 1)?;
        state.plan_concentration(op, args, &charges)
    }

    #[test]
    fn capacity_uses_best_effective_magic_or_hybrid_rank_and_no_gifts() {
        for (rank, slots) in [
            (0, 1),
            (19, 1),
            (20, 2),
            (49, 2),
            (50, 3),
            (59, 3),
            (60, 4),
            (70, 4),
        ] {
            let state = mage(rank);
            assert_eq!(
                state.concentration_view("player"),
                json!({"capacity":slots, "used":0, "available":slots, "effects":[]})
            );
        }
        let mut state = mage(5);
        let hero = state.actors.get_mut("player").unwrap();
        hero.skills.insert("water magic".into(), 5);
        hero.skills.insert("ice magic".into(), 70);
        hero.prepare_magic();
        assert_eq!(capacity(hero), Some(1));
        hero.skill_types.insert("fencing".into(), SkillType::Hybrid);
        assert_eq!(capacity(hero), Some(4));
        hero.skill_types.clear();
        assert_eq!(state.concentration_view("gm"), Value::Null);
        assert_eq!(state.concentration_view("player"), Value::Null);
    }

    #[test]
    fn a_fixed_technique_without_a_typed_school_uses_novice_capacity() {
        let mut state = NarrativeState::from_seed(&json!({"player_character":{
            "name":"Iris","techniques":[{"name":"Net","school":"thread","effect":"Entangle",
                "unique":true,"spell_power":"simple"}]
        }}))
        .unwrap();
        let args = json!({"technique":"Net","concentration":[{"kind":"hold","name":"Web","sustain":true}]});
        let plan = prepare(&state, "use_skill", &args).unwrap();
        state.commit_concentration(plan, &mut json!({}));
        let view = state.concentration_view("player");
        assert_eq!(view["capacity"], 1);
        assert_eq!(view["effects"][0]["school"], "thread");
        assert_eq!(view["available"], 0);
    }

    #[test]
    fn a_rejected_combination_does_not_discover_or_spend_on_its_school() {
        let mut world = World::from_seed_with_dice_seed(&json!({}), 7);
        world
            .activate_narrative(&json!({"player_character":{
                "name":"Iris","skills":{"air magic":5,"water magic":5},
                "skill_types":{"air magic":"magical","water magic":"magical"}
            }}))
            .unwrap();
        let mut args = shield();
        args["combine_with"] = json!(["water magic"]);
        let mut crowded = args.clone();
        crowded["concentration"][0]["kind"] = json!("mass_control");
        let before = json!(world.narrative);
        let error = world
            .narrative_action("use_skill", "mist", &crowded, 1)
            .unwrap_err();
        assert!(error.contains("1 of 1 available, 2 required"));
        assert_eq!(before, json!(world.narrative));
        let result = world
            .narrative_action("use_skill", "mist", &args, 1)
            .unwrap();
        assert_eq!(result["concentration"]["effects"][0]["school"], "ice magic");
        assert!(NarrativeState::from_payload(json!(world.narrative)).is_ok());
    }

    #[test]
    fn planned_effects_add_up_but_only_sustained_effects_persist() {
        let mut state = mage(60);
        let mut args = shield();
        args["concentration"].as_array_mut().unwrap().extend([
            json!({"kind":"hold","name":"Vortex","sustain":true}),
            json!({"kind":"combat_teleport"}),
            json!({"kind":"combat_teleport"}),
        ]);
        let before = json!(state);
        let plan = prepare(&state, "use_skill", &args).unwrap();
        assert_eq!(before, json!(state));
        let mut result = json!({});
        state.commit_concentration(plan, &mut result);
        assert_eq!(result["concentration_cost"], 4);
        let view = state.concentration_view("player");
        assert_eq!(view["used"], 2);
        assert_eq!(view["available"], 2);
        assert_eq!(view["effects"].as_array().unwrap().len(), 2);
        assert_ne!(view["effects"][0]["id"], view["effects"][1]["id"]);
        assert_eq!(view["effects"][0]["school"], "air magic");
        assert_eq!(view["effects"][1]["cost"], 1);
        assert_eq!(state.concentration_view("bystander"), Value::Null);
        assert!(prepare(&state, "use_skill", &shield()).is_err());
        state.clear_concentration();
        assert_eq!(state.concentration_view("player")["available"], 4);
    }

    #[test]
    fn only_a_successful_player_outcome_can_start_a_lasting_effect_on_either_side() {
        for (outcome, attack, defend) in [
            ("success", 1, 0),
            ("partial", 1, 0),
            ("stalemate", 0, 0),
            ("setback", 0, 1),
            ("failure", 0, 1),
        ] {
            for (opponent, used) in [("guard", attack), ("player", defend)] {
                let mut state = mage(20);
                let mut args = shield();
                let charges = state
                    .prepare_costs(0, "resolve", &mut args.clone(), 1)
                    .unwrap();
                args["opponent"] = json!(opponent);
                let plan = state
                    .plan_concentration("resolve", &args, &charges)
                    .unwrap();
                let mut result = json!({"outcome":outcome});
                state.commit_concentration(plan, &mut result);
                assert_eq!(result["concentration_cost"], 1);
                assert_eq!(result["concentration"]["used"], used);
            }
        }
        let mut state = mage(20);
        let plan = prepare(&state, "resolve", &shield()).unwrap();
        state.commit_concentration(plan, &mut json!({}));
        assert!(state.concentration.is_empty());
    }

    #[test]
    fn only_opposed_repeated_casts_infer_one_volley_per_new_action() {
        let mut state = mage(50);
        let mut args = cast();
        args["casts"] = json!(120);
        assert_eq!(prepare(&state, "use_skill", &args).unwrap().cost, 0);
        assert_eq!(prepare(&state, "resolve", &args).unwrap().cost, 0);
        args["opponent"] = json!("guard");
        assert_eq!(prepare(&state, "resolve", &args).unwrap().cost, 2);
        assert!(prepare(&mage(19), "resolve", &args).is_err());
        for (kind, expected) in [
            ("shield", 3),
            ("combat_teleport", 3),
            ("mass_control", 2),
            ("volley", 2),
        ] {
            args["concentration"] = json!([{"kind":kind}]);
            assert_eq!(prepare(&state, "resolve", &args).unwrap().cost, expected);
        }
        let mut ongoing = cast();
        ongoing["concentration"] = json!([{"kind":"volley","sustain":true,"name":"Storm"}]);
        let plan = prepare(&state, "use_skill", &ongoing).unwrap();
        state.commit_concentration(plan, &mut json!({}));
        assert!(prepare(&state, "resolve", &args).is_err());
        args.as_object_mut().unwrap().remove("concentration");
        assert!(prepare(&state, "resolve", &args).is_err());
    }

    #[test]
    fn training_repetitions_do_not_infer_a_volley_or_exempt_combat() {
        let state = mage(20);
        let mut args = json!({"skill":"air magic","casts":120,"spell_power":"minor",
            "training_minutes":30,"focus":"Accuracy","reason":"Practice"});
        assert_eq!(prepare(&state, "practice", &args).unwrap().cost, 0);
        assert_eq!(prepare(&state, "resolve", &args).unwrap().cost, 0);
        args["opponent"] = json!("sparring partner");
        assert_eq!(prepare(&state, "resolve", &args).unwrap().cost, 0);
        for exchange in ["attack", "defend", "disengage"] {
            args["exchange"] = json!(exchange);
            assert_eq!(prepare(&state, "resolve", &args).unwrap().cost, 2);
        }
    }

    #[test]
    fn invalid_requests_and_nonmagical_actions_cannot_reserve_concentration() {
        let state = mage(60);
        for invalid in [
            json!(null),
            json!({}),
            json!([]),
            json!([["hold"]]),
            json!([{"kind":"flight"}]),
            json!([{"kind":1}]),
            json!([{"kind":"volley","cost":1}]),
            json!([{"kind":"shield","school":"light"}]),
            json!([{"kind":"shield","id":"my-id"}]),
            json!([{"kind":"hold","sustain":1}]),
            json!([{"kind":"hold","sustain":true}]),
            json!([{"kind":"hold","name":null}]),
            json!([{"kind":"hold","name":"  "}]),
            json!([{"kind":"hold","name":"X".repeat(181)}]),
            json!([{"kind":"hold","name":"Dome"},{"kind":"shield","name":" dome "}]),
            json!(vec![json!({"kind":"hold"}); 5]),
        ] {
            let mut args = cast();
            args["concentration"] = invalid;
            assert!(prepare(&state, "use_skill", &args).is_err(), "{args}");
        }
        let physical =
            json!({"skill":"fencing","exertion":"minor","concentration":[{"kind":"shield"}]});
        assert!(prepare(&state, "use_skill", &physical).is_err());
        assert!(prepare(&state, "practice", &shield()).is_err());
        for field in ["effect_id", "concentration_cost"] {
            let mut args = shield();
            args[field] = json!(0);
            assert!(prepare(&state, "use_skill", &args).is_err());
        }
        assert!(state
            .plan_concentration("resolve", &shield(), &Charges::default())
            .is_err());
    }

    #[test]
    fn full_capacity_allows_simple_flight_and_rejects_complex_casts_before_spending() {
        let mut world = World::from_seed_with_dice_seed(&json!({}), 7);
        world.narrative = Some(mage(1));
        world
            .narrative_action("use_skill", "private-request", &shield(), 1)
            .unwrap();
        let view = world
            .narrative
            .as_ref()
            .unwrap()
            .concentration_view("player");
        assert!(!view.to_string().contains("private-request"));
        assert!(!view.to_string().contains("Secret gift"));
        let mut flight = cast();
        flight["reason"] = json!("Fly normally");
        let paid = world
            .narrative_action("use_skill", "fly", &flight, 2)
            .unwrap();
        assert_eq!(paid["mana_spent"], 1);
        let before = json!(world.narrative);
        flight["concentration"] = json!([{"kind":"combat_teleport"}]);
        let error = world
            .narrative_action("use_skill", "jump", &flight, 3)
            .unwrap_err();
        assert!(error.contains("release_concentration") && error.contains("simplify"));
        let classify = json!({"skill":"air magic","skill_type":"physical"});
        assert!(world
            .narrative_action("classify_skill", "change", &classify, 3)
            .is_err());
        assert_eq!(before, json!(world.narrative));
    }

    #[test]
    fn release_is_exact_and_receipts_remain_idempotent_after_restore() {
        let mut world = World::from_seed_with_dice_seed(&json!({}), 7);
        world.narrative = Some(mage(20));
        let first = world
            .narrative_action("use_skill", "cast", &shield(), 1)
            .unwrap();
        let id = &first["concentration"]["effects"][0]["id"];
        world.narrative = Some(NarrativeState::from_payload(json!(world.narrative)).unwrap());
        let before = json!(world.narrative);
        for invalid in [
            json!({"effect_id":"unknown","reason":"End"}),
            json!({"effect_id":id}),
            json!({"effect_id":id,"reason":" "}),
            json!({"effect_id":id,"reason":"End","cost":0}),
        ] {
            assert!(world
                .narrative_action("release_concentration", "drop", &invalid, 2)
                .is_err());
        }
        assert_eq!(before, json!(world.narrative));
        let args = json!({"effect_id":id,"reason":"End"});
        let released = world
            .narrative_action("release_concentration", "drop", &args, 2)
            .unwrap();
        assert_eq!(released["released"], *id);
        assert_eq!(released["concentration"]["used"], 0);
        let after = json!(world.narrative);
        assert!(after.get("concentration").is_none());
        world.narrative = Some(NarrativeState::from_payload(after.clone()).unwrap());
        assert_eq!(
            world
                .narrative_action("use_skill", "cast", &shield(), 1)
                .unwrap(),
            first
        );
        assert_eq!(
            world
                .narrative_action("release_concentration", "drop", &args, 2)
                .unwrap(),
            released
        );
        assert!(world
            .narrative_action("use_skill", "cast", &cast(), 1)
            .is_err());
        assert!(world
            .narrative_action("release_concentration", "again", &args, 3)
            .is_err());
        assert_eq!(after, json!(world.narrative));
    }

    #[test]
    fn snapshots_reject_forged_effects_and_taken_out_clears_the_list() {
        let mut world = World::from_seed_with_dice_seed(&json!({}), 7);
        world.narrative = Some(mage(20));
        world
            .narrative_action("use_skill", "cast", &shield(), 1)
            .unwrap();
        let mut state = world.narrative.unwrap();
        for (key, value) in [
            ("name", json!("")),
            ("kind", json!("fake")),
            ("cost", json!(0)),
            ("school", json!("fencing")),
            ("id", json!("focus_2_1")),
            ("extra", json!(true)),
        ] {
            let mut snapshot = json!(state);
            snapshot["concentration"]["effects"][0][key] = value;
            assert!(NarrativeState::from_payload(snapshot).is_err(), "{key}");
        }
        let mut snapshot = json!(state);
        let rows = snapshot["concentration"]["effects"].as_array_mut().unwrap();
        let mut other = rows[0].clone();
        other["name"] = json!("Other");
        rows.push(other);
        assert!(NarrativeState::from_payload(snapshot).is_err());
        state.facts.insert(
            "player/taken_out".into(),
            serde_json::from_value(json!({
                "subject":"player","key":"taken_out","text":"Unconscious"
            }))
            .unwrap(),
        );
        assert!(state.validate_concentration().is_err());
        state.commit_concentration(Plan::default(), &mut json!({}));
        assert!(state.concentration.is_empty());
        assert!(state.validate_concentration().is_ok());
        assert!(prepare(&state, "use_skill", &shield()).is_err());
    }
}
