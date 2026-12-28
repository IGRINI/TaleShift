use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{Fact, NarrativeState, Outcome, Result};
use crate::encounters::{valid_instance_id, CreatureInstance};
use crate::World;

const SERIOUS: u8 = 9;
const OPENING_BONUS: i64 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    #[default]
    Other,
    Attack,
    Defend,
    Disengage,
}

pub(super) struct Check<'a> {
    pub action: Action,
    pub actor: &'a str,
    pub opponent: Option<&'a str>,
    pub turn: u64,
    pub outcome: Outcome,
    pub stakes: &'a BTreeMap<Outcome, Vec<Fact>>,
    pub opening: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Warning,
    Engaged,
    Pressured,
    Opening,
    Withdrawing,
    Disengaged,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Next {
    Player,
    Counter,
    Peril,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Position {
    phase: Phase,
    next: Next,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Exchange {
    place: String,
    template_id: String,
    arrival: i64,
    turn: u64,
    position: Position,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Exchanges(BTreeMap<String, Exchange>);

fn arrival(world: &World) -> i64 {
    world
        .world_canon
        .event_log
        .events
        .iter()
        .rev()
        .find(|event| {
            matches!(
                event.kind.as_str(),
                "move_player" | "travel_player" | "fly_player" | "relocate_player" | "atlas_travel"
            )
        })
        .map_or(0, |event| event.seq)
}

fn takes_initiative(c: &CreatureInstance) -> bool {
    !c.player_mount && c.template.aggression >= 3 && c.template.initiative >= 3
}

fn defeat(fact: &Fact) -> bool {
    matches!(fact.key.as_str(), "taken_out" | "condition.taken_out")
}

fn withdrawal(fact: &Fact) -> bool {
    matches!(
        fact.key.as_str(),
        "condition.hidden" | "condition.withdrawal"
    )
}

impl Position {
    fn initial(c: &CreatureInstance) -> Self {
        if takes_initiative(c) {
            Self {
                phase: Phase::Warning,
                next: Next::Counter,
            }
        } else {
            Self {
                phase: Phase::Engaged,
                next: Next::Player,
            }
        }
    }

    fn can_finish(self) -> bool {
        self.phase == Phase::Opening && self.next == Next::Player
    }

    fn status(self, c: &CreatureInstance) -> Value {
        json!({
            "creature_id": c.id, "place": c.place_id, "phase": self.phase,
            "can_finish": self.can_finish(), "counter_due": self.next != Next::Player,
            "player_at_risk": self.next == Next::Peril,
        })
    }

    fn advance(self) -> Phase {
        match self.phase {
            Phase::Pressured | Phase::Opening => Phase::Opening,
            _ => Phase::Pressured,
        }
    }

    fn progress(self) -> Phase {
        match self.phase {
            Phase::Pressured | Phase::Opening => self.phase,
            _ => Phase::Engaged,
        }
    }

    fn attack(self, outcome: Outcome, initiative: u8) -> Self {
        let phase = match outcome {
            Outcome::Success => Phase::Opening,
            Outcome::Partial => self.advance(),
            _ => self.progress(),
        };
        let next = match outcome {
            Outcome::Failure | Outcome::Setback => Next::Peril,
            Outcome::Success if initiative == 0 => Next::Player,
            _ => Next::Counter,
        };
        Self { phase, next }
    }

    fn defend(self, outcome: Outcome) -> Self {
        let phase = match outcome {
            Outcome::Failure => Phase::Opening,
            Outcome::Setback | Outcome::Stalemate => self.advance(),
            _ => self.progress(),
        };
        Self {
            phase,
            next: Next::Player,
        }
    }
}

impl Check<'_> {
    fn creature<'a>(&self, world: &'a World) -> Result<Option<&'a CreatureInstance>> {
        let other = match (self.actor, self.opponent) {
            ("player", Some(id)) | (id, Some("player")) => Some(id),
            _ => None,
        };
        let serious = |id: &str| {
            world
                .creatures
                .get(id)
                .filter(|c| c.template.strength >= SERIOUS)
        };
        for f in self.stakes.values().flatten().filter(|f| defeat(f)) {
            if serious(&f.subject).is_some() && other != Some(f.subject.as_str()) {
                return Err("A serious creature must face the player directly. Use exchange=attack to create an opening without taken_out.".into());
            }
            if f.subject == "player"
                && self.action != Action::Defend
                && self.actor != "player"
                && other.and_then(|id| world.present_creature(id)).is_some()
            {
                return Err("Remove player taken_out. A creature can take out the player only on its own successful strike after the player chooses how to defend.".into());
            }
        }
        if self.action != Action::Other {
            let directed = match self.action {
                Action::Defend => self.opponent == Some("player"),
                _ => self.actor == "player",
            };
            if other.and_then(|id| world.present_creature(id)).is_none() || !directed {
                return Err("Use attack or disengage as player against the opponent, or defend as the attacker against player.".into());
            }
        }
        Ok(other.and_then(serious))
    }

    fn check_stakes(&self, c: &CreatureInstance, position: Position) -> Result<()> {
        for (branch, facts) in self.stakes {
            for f in facts.iter().filter(|f| defeat(f)) {
                let can_win = match self.action {
                    Action::Attack => f.subject == c.id && (position.can_finish() || self.opening),
                    Action::Defend => f.subject == "player" && position.next == Next::Peril,
                    _ => false,
                };
                if *branch != Outcome::Success || !can_win {
                    return Err("Remove taken_out from the stakes. Use exchange=attack for position or injury, then defend against the warned counter. Only stake taken_out on attack success with an earned opening, or on defend success against a player already at risk.".into());
                }
            }
        }
        if self.action == Action::Defend
            && !self.stakes.get(&Outcome::Success).is_some_and(|facts| {
                facts.iter().any(|f| {
                    f.subject == "player"
                        && f.edge <= 0
                        && f.key != "ability"
                        && !f.key.starts_with("ability.")
                        && f.xp_multiplier.is_none()
                        && f.mana.is_none()
                        && f.stamina.is_none()
                })
            })
        {
            return Err("The creature acts on defend. Give stakes.success a concrete cost for the player, such as an injury, restriction or loss of position.".into());
        }
        Ok(())
    }

    fn transition(&self, c: &CreatureInstance, position: Position) -> Result<Option<Position>> {
        if position.phase == Phase::Withdrawing
            && matches!(self.action, Action::Attack | Action::Disengage)
        {
            return Err("Withdrawal is underway. Warn of the parting strike and resolve one defend with the player's chosen response to finish leaving.".into());
        }
        if self.action == Action::Attack
            && position.next != Next::Player
            && !(position.phase == Phase::Warning && self.opening)
        {
            return Err("The creature has the initiative. Warn the player and await their choice. Use exchange=defend with the creature as actor, the player's chosen opposition_ability and opposition_skill, and a cost to the player on success instead of taking the creature out. Disengage is also available.".into());
        }
        if self.action == Action::Defend && position.next == Next::Player {
            return Err(
                "No pending attack from this creature. Let the player act or disengage.".into(),
            );
        }
        self.check_stakes(c, position)?;
        let results = self
            .stakes
            .get(&self.outcome)
            .map_or(&[][..], Vec::as_slice);
        let phase = if results.iter().any(defeat) {
            Phase::Ended
        } else if results.iter().any(|f| f.subject == c.id && withdrawal(f))
            || self.action == Action::Disengage
                && matches!(self.outcome, Outcome::Success | Outcome::Partial)
            || self.action == Action::Defend && position.phase == Phase::Withdrawing
        {
            Phase::Disengaged
        } else {
            return Ok(match self.action {
                Action::Other => None,
                Action::Attack => Some(position.attack(self.outcome, c.template.initiative)),
                Action::Defend => Some(position.defend(self.outcome)),
                Action::Disengage => Some(Position {
                    phase: Phase::Withdrawing,
                    next: if self.outcome == Outcome::Failure || position.next == Next::Peril {
                        Next::Peril
                    } else {
                        Next::Counter
                    },
                }),
            });
        };
        Ok(Some(Position {
            phase,
            next: Next::Player,
        }))
    }
}

impl Exchanges {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn validate(&self) -> Result<()> {
        for (id, exchange) in &self.0 {
            let position = exchange.position;
            if !valid_instance_id(id)
                || !crate::bestiary::valid_id(&exchange.template_id)
                || !super::sheet::token(&exchange.place)
                || exchange.arrival < 0
                || matches!(position.phase, Phase::Warning | Phase::Ended)
                || position.phase == Phase::Withdrawing && position.next == Next::Player
                || position.phase == Phase::Disengaged && position.next != Next::Player
            {
                return Err("Invalid narrative exchange".into());
            }
        }
        Ok(())
    }

    fn current(&self, c: &CreatureInstance, arrival: i64) -> Option<&Exchange> {
        self.0.get(&c.id).filter(|e| {
            e.place == c.place_id && e.template_id == c.template.id && e.arrival == arrival
        })
    }

    fn active(&self, c: &CreatureInstance, visit: i64) -> Option<Position> {
        let position = match self.current(c, visit) {
            Some(e) => e.position,
            None if takes_initiative(c) => Position::initial(c),
            None => return None,
        };
        (position.phase != Phase::Disengaged).then_some(position)
    }

    fn check_noncombat(&self, world: &World, check: &Check<'_>) -> Result<()> {
        let mut visit = None;
        for f in check.stakes.values().flatten() {
            if withdrawal(f)
                || (f.edge == 0
                    && !f.key.starts_with("injury.")
                    && !f.key.starts_with("restriction."))
            {
                continue;
            }
            let incoming = check.action == Action::Other
                && check.opponent == Some("player")
                && f.subject == "player"
                && f.edge <= 0;
            let subject = if incoming { check.actor } else { &f.subject };
            if world.present_creature(subject).is_some_and(|c| {
                c.visible
                    && c.template.strength >= SERIOUS
                    && self
                        .active(c, *visit.get_or_insert_with(|| arrival(world)))
                        .is_some()
            }) {
                if incoming {
                    return Err("Use exchange=defend after the player's choice to risk injury from this creature. Keep neutral checks free of combat costs.".into());
                }
                return Err("Use exchange=attack for injuries, restrictions or edges on a fighting creature. Answer a pending counter with defend first. For scouting or negotiation keep the stakes noncombat.".into());
            }
        }
        Ok(())
    }

    pub(super) fn view(&self, world: &World, state: &NarrativeState, reader: &str) -> Vec<Value> {
        if !matches!(reader, "player" | "gm") || state.is_taken_out("player") {
            return vec![];
        }
        let visit = if self.is_empty() { 0 } else { arrival(world) };
        world
            .creatures
            .values()
            .filter(|c| {
                c.active
                    && c.visible
                    && c.place_id == world.encounter_place_id()
                    && c.template.strength >= SERIOUS
                    && !state.is_taken_out(&c.id)
            })
            .filter_map(|c| self.active(c, visit).map(|p| p.status(c)))
            .collect()
    }

    pub(super) fn attack_bonus(
        &self,
        world: &World,
        actor: &str,
        opponent: Option<&str>,
        action: Action,
    ) -> i64 {
        if action != Action::Attack || actor != "player" {
            return 0;
        }
        opponent
            .and_then(|id| world.present_creature(id))
            .filter(|c| c.visible && c.template.strength >= SERIOUS)
            .and_then(|c| self.current(c, arrival(world)))
            .filter(|e| e.position.can_finish())
            .map_or(0, |_| OPENING_BONUS)
    }

    pub(super) fn resolve(&mut self, world: &World, check: Check<'_>) -> Result<Option<Value>> {
        if matches!(check.action, Action::Other | Action::Disengage) {
            self.check_noncombat(world, &check)?;
        }
        let Some(c) = check.creature(world)? else {
            return Ok(None);
        };
        if !c.visible || !c.active || c.place_id != world.encounter_place_id() {
            return if check.action == Action::Other && !check.stakes.values().flatten().any(defeat)
            {
                Ok(None)
            } else {
                Err("Reveal a present opponent before combat. Scouting or hiding uses exchange=other without taken_out.".into())
            };
        }
        let visit = arrival(world);
        let current = self.current(c, visit);
        if check.action != Action::Other && current.is_some_and(|e| check.turn <= e.turn) {
            return Err("This exchange already resolved. Warn of any pending counter and wait for the player's next choice.".into());
        }
        let position = current.map_or_else(|| Position::initial(c), |e| e.position);
        let Some(next) = check.transition(c, position)? else {
            return Ok(None);
        };
        self.0
            .retain(|_, e| e.place == c.place_id && e.arrival == visit);
        if next.phase == Phase::Ended {
            self.0.remove(&c.id);
        } else {
            self.0.insert(
                c.id.clone(),
                Exchange {
                    place: c.place_id.clone(),
                    template_id: c.template.id.clone(),
                    arrival: visit,
                    turn: check.turn,
                    position: next,
                },
            );
        }
        Ok(Some(next.status(c)))
    }
}

impl NarrativeState {
    pub(crate) fn forget_exchange(&mut self, id: &str) {
        self.exchanges.0.remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bestiary::starter_pack, CanonEvent, MersenneTwister};
    use std::sync::Arc;

    fn encounter() -> World {
        let mut world = World::empty_with_rng(MersenneTwister::from_u128_seed(12));
        world.scene.location_id = "ridge".into();
        world
            .activate_narrative(&json!({"player_character":{
                "name":"Scout", "abilities":{"str":24,"dex":10,"wis":12}
            }}))
            .unwrap();
        add(&mut world, "elder", 10, 2, 1);
        world
    }

    fn add(world: &mut World, id: &str, strength: u8, aggression: u8, initiative: u8) {
        let mut card = starter_pack().creatures.remove(0);
        card.id = "ridge_drake".into();
        card.strength = strength;
        card.aggression = aggression;
        card.initiative = initiative;
        card.abilities.insert("str".into(), 10);
        card.abilities.insert("dex".into(), 22);
        let c = CreatureInstance::from_template(id, id, "ridge", Arc::new(card), true).unwrap();
        world.creatures.insert(id.into(), c);
    }

    fn attack(id: &str) -> Value {
        json!({"exchange":"attack", "intent":"Control the ridge", "approach":"Sweep the ledge",
            "ability":"str", "opponent":id, "opposition_ability":"str"})
    }

    fn defend(id: &str) -> Value {
        json!({"exchange":"defend", "intent":"Drive away the scout", "approach":"Claw strike",
            "actor":id, "ability":"dex", "opponent":"player", "opposition_ability":"dex",
            "stakes":{"success":[{"subject":"player","key":"injury.arm","text":"Cut on the arm","readers":["player"]}]}})
    }

    fn finish(id: &str) -> Value {
        let mut args = attack(id);
        args["stakes"] =
            json!({"success":[{"subject":id,"key":"condition.taken_out","text":"Pinned"}]});
        args
    }

    fn act(world: &mut World, args: &Value, turn: u64) -> Value {
        let id = format!(
            "{}-{turn}-{}-{}",
            args["exchange"], args["actor"], args["opponent"]
        );
        world.narrative_action("resolve", &id, args, turn).unwrap()
    }

    fn refused(world: &mut World, args: &Value, turn: u64) {
        let before = json!(world.narrative);
        let error = world
            .narrative_action("resolve", "rejected", args, turn)
            .unwrap_err();
        assert_eq!(json!(world.narrative), before, "{error}");
    }

    fn visible(world: &World) -> Vec<Value> {
        let state = world.narrative.as_ref().unwrap();
        state.exchanges.view(world, state, "player")
    }

    #[test]
    fn a_frontal_success_requires_a_real_counter_before_loot_and_retries_are_inert() {
        let mut world = encounter();
        let end = finish("elder");
        refused(&mut world, &end, 1);
        let mut untagged = end.clone();
        untagged.as_object_mut().unwrap().remove("exchange");
        untagged["stakes"]["success"][0]["key"] = json!("taken_out");
        refused(&mut world, &untagged, 1);
        let mut bypass = end.clone();
        bypass["opening"] = json!(true);
        refused(&mut world, &bypass, 1);
        let first = act(&mut world, &attack("elder"), 1);
        assert_eq!(first["outcome"], "success");
        assert_eq!(first["exchange"]["counter_due"], true);
        assert_eq!(first["exchange"]["can_finish"], false);
        let counter = defend("elder");
        refused(&mut world, &counter, 1);
        refused(&mut world, &end, 2);
        let mut harmless = counter.clone();
        harmless["stakes"] = json!({});
        refused(&mut world, &harmless, 2);
        harmless["stakes"] =
            json!({"success":[{"subject":"player","key":"ability.flight","text":"Can fly"}]});
        refused(&mut world, &harmless, 2);
        let mut reverse = counter.clone();
        reverse["stakes"]["failure"] = end["stakes"]["success"].clone();
        refused(&mut world, &reverse, 2);
        assert!(world.defeat_creature("elder", &json!({})).is_err());
        assert!(world.trophy_context("elder").is_none());
        assert!(world
            .change_creatures(&json!([{"id":"elder","transition":"taken_out"}]))
            .is_err());

        let response = act(&mut world, &counter, 2);
        assert_eq!(response["outcome"], "success");
        assert!(world
            .narrative
            .as_ref()
            .unwrap()
            .has_resolved_condition("player", "injury.arm"));
        assert_eq!(response["exchange"]["can_finish"], true);
        refused(&mut world, &untagged, 3);
        let result = act(&mut world, &end, 3);
        assert_eq!(result["exchange"]["phase"], "ended");
        assert!(world.trophy_context("elder").is_some());
        let saved = json!(world.narrative);
        assert_eq!(act(&mut world, &attack("elder"), 1), first);
        assert_eq!(act(&mut world, &end, 3), result);
        assert_eq!(json!(world.narrative), saved);
        assert!(visible(&world).is_empty());
    }

    #[test]
    fn partial_attack_and_active_defense_break_a_deterministic_tie() {
        let mut world = encounter();
        let mut strike = attack("elder");
        strike["ability"] = json!("wis");
        let hit = act(&mut world, &strike, 1);
        assert_eq!(hit["outcome"], "partial");
        assert_eq!(hit["exchange"]["phase"], "pressured");
        let mut block = defend("elder");
        block["ability"] = json!("str");
        block["opposition_ability"] = json!("wis");
        let result = act(&mut world, &block, 2);
        assert_eq!(result["outcome"], "setback");
        assert_eq!(result["exchange"]["can_finish"], true);
        assert!(!world
            .narrative
            .as_ref()
            .unwrap()
            .has_resolved_condition("player", "injury.arm"));
        let mut study = attack("elder");
        study["exchange"] = json!("other");
        study["ability"] = json!("dex");
        let neutral = act(&mut world, &study, 3);
        assert_eq!(neutral["outcome"], "stalemate");
        assert!(neutral.get("exchange").is_none());
        let mut blow = finish("elder");
        blow["ability"] = json!("dex");
        assert_eq!(act(&mut world, &blow, 3)["outcome"], "success");
    }

    #[test]
    fn initiative_warns_without_a_free_defeat_and_only_a_warned_loss_can_end_play() {
        let mut world = encounter();
        add(&mut world, "hunter", 9, 3, 4);
        let warning = visible(&world);
        assert_eq!(
            warning,
            vec![
                json!({"creature_id":"hunter","phase":"warning","place":"ridge",
            "counter_due":true,"can_finish":false,"player_at_risk":false})
            ]
        );
        refused(&mut world, &attack("hunter"), 1);
        let mut lethal = defend("hunter");
        lethal["stakes"]["success"][0]["key"] = json!("taken_out");
        refused(&mut world, &lethal, 1);
        let mut wrong = defend("hunter");
        wrong["exchange"] = json!("attack");
        refused(&mut world, &wrong, 1);
        let blocked = act(&mut world, &defend("hunter"), 1);
        assert_eq!(blocked["exchange"]["counter_due"], false);
        refused(&mut world, &defend("hunter"), 2);
        let mut miss = attack("hunter");
        miss["ability"] = json!("dex");
        miss["opposition_ability"] = json!("dex");
        assert_eq!(
            act(&mut world, &miss, 2)["exchange"]["player_at_risk"],
            true
        );
        assert_eq!(act(&mut world, &lethal, 3)["exchange"]["phase"], "ended");
        assert!(world.narrative.as_ref().unwrap().is_taken_out("player"));
        assert!(visible(&world).is_empty());
    }

    #[test]
    fn only_a_matching_vulnerability_allows_a_prepared_first_strike() {
        let mut world = encounter();
        let template = Arc::make_mut(&mut world.creatures.get_mut("elder").unwrap().template);
        template.capabilities.push("ability.vulnerable.cold".into());
        template.aggression = 4;
        template.initiative = 4;
        let mut blow = finish("elder");
        blow["effect"] = json!("fire");
        refused(&mut world, &blow, 1);
        blow["effect"] = json!("cold");
        blow["exchange"] = json!("other");
        refused(&mut world, &blow, 1);
        blow["exchange"] = json!("attack");
        assert_eq!(act(&mut world, &blow, 1)["exchange"]["phase"], "ended");
    }

    #[test]
    fn weak_enemies_and_other_checks_do_not_consume_or_copy_an_opening() {
        let mut world = encounter();
        add(&mut world, "sibling", 10, 2, 1);
        add(&mut world, "pup", 8, 4, 4);
        let mut talk = attack("elder");
        talk.as_object_mut().unwrap().remove("exchange");
        assert!(act(&mut world, &talk, 1).get("exchange").is_none());
        assert!(visible(&world).is_empty());
        act(&mut world, &attack("elder"), 1);
        act(&mut world, &attack("sibling"), 1);
        let mut weak = finish("pup");
        weak.as_object_mut().unwrap().remove("exchange");
        act(&mut world, &weak, 1);
        assert!(world.narrative.as_ref().unwrap().is_taken_out("pup"));
        assert_eq!(visible(&world).len(), 2);
        act(&mut world, &defend("elder"), 2);
        refused(&mut world, &finish("sibling"), 3);
        let mut proxy = finish("elder");
        proxy["actor"] = json!("sibling");
        proxy["exchange"] = json!("other");
        refused(&mut world, &proxy, 3);
        let mut leave = attack("sibling");
        leave["exchange"] = json!("disengage");
        assert_eq!(
            act(&mut world, &leave, 3)["exchange"]["phase"],
            "disengaged"
        );
        assert_eq!(visible(&world).len(), 1);
        assert_eq!(visible(&world)[0]["can_finish"], true);
        assert!(!world.narrative.as_ref().unwrap().is_taken_out("sibling"));
        refused(&mut world, &attack("sibling"), 3);
    }

    #[test]
    fn a_failed_escape_has_one_parting_strike_even_if_defense_loses() {
        let mut world = encounter();
        add(&mut world, "hunter", 9, 4, 3);
        let mut escape = attack("hunter");
        escape["exchange"] = json!("disengage");
        escape["ability"] = json!("dex");
        escape["opposition_ability"] = json!("dex");
        let failure = act(&mut world, &escape, 1);
        assert_eq!(failure["exchange"]["phase"], "withdrawing");
        assert_eq!(failure["exchange"]["counter_due"], true);
        refused(&mut world, &escape, 2);
        refused(&mut world, &attack("hunter"), 2);
        world.narrative = Some(NarrativeState::from_payload(json!(world.narrative)).unwrap());
        let last = act(&mut world, &defend("hunter"), 2);
        assert_eq!(last["outcome"], "success");
        assert_eq!(last["exchange"]["phase"], "disengaged");
        assert!(visible(&world).is_empty());
        assert!(world
            .narrative
            .as_ref()
            .unwrap()
            .has_resolved_condition("player", "injury.arm"));
        refused(&mut world, &defend("hunter"), 3);
    }

    #[test]
    fn partial_exit_ends_the_warning_without_awarding_a_defeat() {
        let mut world = encounter();
        add(&mut world, "hunter", 9, 4, 3);
        let mut escape = attack("hunter");
        escape["exchange"] = json!("disengage");
        escape["ability"] = json!("wis");
        escape["opposition_ability"] = json!("str");
        let mut fake = escape.clone();
        fake["stakes"] = finish("hunter")["stakes"].clone();
        refused(&mut world, &fake, 3);
        let result = act(&mut world, &escape, 3);
        assert_eq!(result["outcome"], "partial");
        assert_eq!(result["exchange"]["phase"], "disengaged");
        assert!(visible(&world).is_empty());
        refused(&mut world, &defend("hunter"), 4);
        refused(&mut world, &finish("hunter"), 4);
        assert!(world.defeat_creature("hunter", &json!({})).is_err());
        let mut reengage = attack("hunter");
        reengage["ability"] = json!("dex");
        assert_eq!(
            act(&mut world, &reengage, 4)["exchange"]["phase"],
            "engaged"
        );
        NarrativeState::from_payload(json!(world.narrative)).unwrap();
    }

    #[test]
    fn noncombat_checks_cannot_disarm_a_pending_attacker_or_invent_a_loss() {
        let mut world = encounter();
        add(&mut world, "pup", 5, 1, 0);
        Arc::make_mut(&mut world.creatures.get_mut("elder").unwrap().template)
            .capabilities
            .push("ability.immune.fire".into());
        let mut hit = attack("elder");
        hit["effect"] = json!("physical");
        act(&mut world, &hit, 1);
        let mut scout = hit;
        scout.as_object_mut().unwrap().remove("exchange");
        scout["stakes"] = json!({"success":[{"subject":"elder","key":"restriction.immune.fire","text":"Ward broken"}]});
        refused(&mut world, &scout, 2);
        scout["exchange"] = json!("disengage");
        refused(&mut world, &scout, 2);
        scout["exchange"] = json!("other");
        scout.as_object_mut().unwrap().remove("effect");
        scout["actor"] = json!("pup");
        refused(&mut world, &scout, 2);
        let mut hurt = defend("elder");
        hurt.as_object_mut().unwrap().remove("exchange");
        refused(&mut world, &hurt, 2);
        let mut proxy = defend("pup");
        proxy["exchange"] = json!("other");
        proxy["stakes"]["success"][0]["key"] = json!("condition.taken_out");
        refused(&mut world, &proxy, 2);
        let mut talk = attack("elder");
        talk["exchange"] = json!("other");
        talk["stakes"] =
            json!({"success":[{"subject":"player","key":"hint","text":"Knows the password"}]});
        act(&mut world, &talk, 2);
        assert_eq!(visible(&world)[0]["counter_due"], true);
        talk["opponent"] = json!("pup");
        talk["stakes"] =
            json!({"success":[{"subject":"pup","key":"restriction.flight","text":"Wings furled"}]});
        act(&mut world, &talk, 2);
        assert_eq!(visible(&world).len(), 1);
        let mut truce = attack("elder");
        truce["exchange"] = json!("other");
        truce["effect"] = json!("physical");
        truce["stakes"] = json!({"success":[{"subject":"elder","key":"condition.withdrawal","text":"Leaves under truce"}]});
        act(&mut world, &truce, 3);
        assert!(visible(&world).is_empty());
        assert!(world.trophy_context("elder").is_none());
    }

    #[test]
    fn a_pending_exchange_cannot_be_reused_after_withdrawal_or_a_new_visit() {
        let mut world = encounter();
        add(&mut world, "stag", 10, 1, 0);
        let status = act(&mut world, &attack("stag"), 1);
        assert_eq!(status["exchange"]["can_finish"], true);
        for transition in ["withdraw", "return"] {
            world
                .change_creatures(&json!([{"id":"stag","transition":transition}]))
                .unwrap();
            assert!(visible(&world).is_empty());
        }
        refused(&mut world, &finish("stag"), 2);
        act(&mut world, &attack("elder"), 2);
        act(&mut world, &defend("elder"), 3);
        assert_eq!(visible(&world)[0]["can_finish"], true);
        world.scene.location_id = "valley".into();
        assert!(visible(&world).is_empty());
        world.scene.location_id = "ridge".into();
        world.world_canon.event_log.append(CanonEvent {
            kind: "move_player".into(),
            place_id: "ridge".into(),
            ..Default::default()
        });
        assert!(visible(&world).is_empty());
        refused(&mut world, &finish("elder"), 4);
        refused(&mut world, &defend("elder"), 4);
        act(&mut world, &attack("elder"), 4);
        Arc::make_mut(&mut world.creatures.get_mut("elder").unwrap().template).id =
            "replacement".into();
        assert!(visible(&world).is_empty());
        refused(&mut world, &defend("elder"), 5);
    }

    #[test]
    fn hidden_creatures_do_not_leak_or_grant_combat_progress() {
        let mut world = encounter();
        add(&mut world, "stalker", 9, 4, 4);
        world.creatures.get_mut("stalker").unwrap().visible = false;
        refused(&mut world, &defend("stalker"), 1);
        refused(&mut world, &attack("stalker"), 1);
        let mut study = attack("stalker");
        study["exchange"] = json!("other");
        act(&mut world, &study, 1);
        let state = world.narrative.as_ref().unwrap();
        assert!(!state.player_view(&world).to_string().contains("stalker"));
        assert!(state.exchanges.is_empty());
        world.creatures.get_mut("stalker").unwrap().visible = true;
        let state = world.narrative.as_ref().unwrap();
        assert!(state.exchanges.view(&world, state, "guard").is_empty());
        assert_eq!(visible(&world)[0]["phase"], "warning");
    }

    #[test]
    fn old_snapshots_default_to_no_fight_and_round_trips_keep_pending_choices() {
        let mut world = encounter();
        let legacy = json!(world.narrative);
        assert!(legacy.get("exchanges").is_none());
        world.narrative = Some(NarrativeState::from_payload(legacy).unwrap());
        let first = act(&mut world, &attack("elder"), 1);
        let saved = json!(world.narrative);
        world.narrative = Some(NarrativeState::from_payload(saved.clone()).unwrap());
        assert_eq!(act(&mut world, &attack("elder"), 1), first);
        assert_eq!(json!(world.narrative), saved);
        assert_eq!(visible(&world), vec![first["exchange"].clone()]);
        for (field, invalid) in [
            ("place", json!("")),
            ("template_id", json!("/")),
            ("arrival", json!(-1)),
            ("position", json!({"phase":"ended","next":"player"})),
            ("position", json!({"phase":"withdrawing","next":"player"})),
            ("position", json!({"phase":"disengaged","next":"peril"})),
        ] {
            let mut corrupted = saved.clone();
            corrupted["exchanges"]["elder"][field] = invalid;
            assert!(NarrativeState::from_payload(corrupted).is_err());
        }
        refused(&mut world, &finish("elder"), 2);
        act(&mut world, &defend("elder"), 2);
    }

    #[test]
    fn repeated_equal_scores_converge_without_requiring_a_new_approach() {
        let mut world = encounter();
        let mut push = attack("elder");
        push["ability"] = json!("dex");
        let mut brace = defend("elder");
        brace["ability"] = json!("str");
        for (turn, check) in [(1, &push), (2, &brace), (3, &push), (4, &brace)] {
            assert_eq!(act(&mut world, check, turn)["outcome"], "stalemate");
        }
        assert_eq!(visible(&world)[0]["can_finish"], true);
        push["stakes"] = finish("elder")["stakes"].clone();
        assert_eq!(act(&mut world, &push, 5)["outcome"], "success");
    }
}
