mod actors;
pub mod authoring;
mod conflict;
mod fiction;
mod geography;
mod flight;
mod responses;
mod retrieval;
mod rolls;
mod tasks;
mod views;
mod zones;

use crate::rng::MersenneTwister;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub use actors::{FateActor, Stunt};
use conflict::{Advancement, Compel, Conflict};
use fiction::{Fact, Observation, Technique};
use rolls::Check;

pub type FateResult<T> = Result<T, String>;
pub(super) const PLAYER: &str = "player";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FateState {
    pub version: u32,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) seen_places: BTreeMap<String, u64>,
    scene: u64,
    session: u64,
    arc: u64,
    gm_points: i32,
    gm_carry: i32,
    npc_carry: BTreeMap<String, i32>,
    actors: BTreeMap<String, FateActor>,
    aspects: BTreeMap<String, Aspect>,
    facts: BTreeMap<String, Fact>,
    #[serde(default)]
    tasks: BTreeMap<String, tasks::SceneTask>,
    observations: Vec<Observation>,
    techniques: BTreeMap<String, Technique>,
    #[serde(default)]
    technique_redirects: BTreeMap<String, String>,
    events: Vec<History>,
    receipts: BTreeMap<String, Receipt>,
    pending: Option<Check>,
    compel: Option<Compel>,
    conflict: Option<Conflict>,
    advancement: Vec<Advancement>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Aspect {
    label: String,
    owner: String,
    kind: String,
    readers: BTreeSet<String>,
    free: BTreeMap<String, u32>,
    active: bool,
    boost: bool,
}

impl Aspect {
    fn visible(&self, reader: &str) -> bool {
        reader == "gm"
            || (self.owner == reader && self.kind != "situational" && self.readers.is_empty())
            || self.readers.contains("public")
            || self.readers.contains(reader)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Receipt {
    op: String,
    args: Value,
    result: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct History {
    revision: u64,
    scene: u64,
    session: u64,
    id: String,
    kind: String,
    subject: String,
    text: String,
    readers: BTreeSet<String>,
}

pub(super) fn field<'a>(args: &'a Value, key: &str) -> FateResult<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 4000)
        .ok_or_else(|| format!("missing_or_invalid_{key}"))
}

pub(super) fn optional<'a>(args: &'a Value, key: &str, fallback: &'a str) -> &'a str {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or(fallback)
}

pub(super) fn number(args: &Value, key: &str, low: i32, high: i32) -> FateResult<i32> {
    let n = args
        .get(key)
        .and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok());
    n.filter(|n| (low..=high).contains(n))
        .ok_or_else(|| format!("invalid_{key}"))
}

pub(super) fn audience(args: &Value) -> FateResult<BTreeSet<String>> {
    let Some(list) = args.get("readers") else {
        return Ok(BTreeSet::new());
    };
    list.as_array()
        .ok_or("invalid_readers")?
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| "invalid_reader".into())
        })
        .collect()
}

impl FateState {
    pub fn has_open_decision(&self) -> bool {
        self.pending.is_some() || self.compel.is_some()
    }
    pub fn awaiting_player(&self) -> bool {
        self.compel.as_ref().is_some_and(|c| c.actor == PLAYER)
            || self
                .pending
                .as_ref()
                .is_some_and(|c| match c.stage.as_str() {
                    "before_roll" | "rolled" => c.player_involved(),
                    "harm" => c.opponent.as_deref() == Some(PLAYER),
                    _ => false,
                })
    }
    pub fn from_payload(payload: Value) -> FateResult<Self> {
        let state: Self =
            serde_json::from_value(payload).map_err(|e| format!("invalid Fate snapshot: {e}"))?;
        if state.version != 1 {
            return Err("unsupported_fate_version".into());
        }
        if state.scene == 0
            || state.session == 0
            || state.arc == 0
            || state.gm_points < 0
            || !state.actors.contains_key(PLAYER)
        {
            return Err("invalid_fate_state".into());
        }
        for actor in state.actors.values() {
            if actor.name.trim().is_empty()
                || actor.refresh < 1
                || actor.points < 0
                || actor.skills.values().any(|n| !(0..=8).contains(n))
                || !(0..=actor.capacity("physical")?).contains(&actor.physical)
                || !(0..=actor.capacity("mental")?).contains(&actor.mental)
                || actor
                    .aspects
                    .iter()
                    .any(|id| !state.aspects.contains_key(id))
                || actor
                    .consequences
                    .values()
                    .any(|c| !state.aspects.contains_key(&c.aspect_id))
            {
                return Err("invalid_fate_actor_state".into());
            }
        }
        if state.pending.as_ref().is_some_and(|c| {
            !state.actors.contains_key(&c.actor)
                || c.opponent
                    .as_ref()
                    .is_some_and(|id| !state.actors.contains_key(id))
                || !matches!(
                    c.stage.as_str(),
                    "rolled" | "before_roll" | "harm" | "gm_response"
                )
        }) {
            return Err("invalid_fate_decision_state".into());
        }
        Ok(state)
    }

    pub fn from_seed(seed: &Value) -> FateResult<Self> {
        let seed = seed.get("fate").unwrap_or(seed);
        if !seed.is_object() {
            return Err("invalid_fate_seed".into());
        }
        let mut state = Self {
            seen_places: BTreeMap::new(),
            version: 1,
            revision: 0,
            scene: 1,
            session: 1,
            arc: 1,
            gm_points: 1,
            gm_carry: 0,
            npc_carry: BTreeMap::new(),
            actors: BTreeMap::new(),
            aspects: BTreeMap::new(),
            facts: BTreeMap::new(),
            tasks: BTreeMap::new(),
            observations: Vec::new(),
            techniques: BTreeMap::new(),
            technique_redirects: BTreeMap::new(),
            events: Vec::new(),
            receipts: BTreeMap::new(),
            pending: None,
            compel: None,
            conflict: None,
            advancement: Vec::new(),
        };
        let default = actors::courier();
        let sheet = seed
            .get("player_character")
            .or_else(|| seed.get("player"))
            .unwrap_or(&default);
        state.add_actor(PLAYER, sheet)?;
        if let Some(npcs) = seed.get("npcs") {
            for (id, sheet) in npcs.as_object().ok_or("invalid_npcs")? {
                if id.is_empty() || matches!(id.as_str(), "player" | "gm" | "public" | "scene") {
                    return Err("invalid_npc_id".into());
                }
                state.add_actor(id, sheet)?;
            }
        }
        for (key, op) in [("facts", "record_fact"), ("techniques", "learn_technique")] {
            if let Some(entries) = seed.get(key) {
                for (n, item) in entries
                    .as_array()
                    .ok_or_else(|| format!("invalid_{key}"))?
                    .iter()
                    .enumerate()
                {
                    let mut args = item.clone();
                    if !args.is_object() {
                        return Err(format!("invalid_{key}"));
                    }
                    args["request_id"] = json!(format!("seed.{key}.{n}"));
                    match op {
                        "record_fact" => state.record_fact(&args)?,
                        _ => state.learn_technique(&args)?,
                    };
                }
            }
        }
        Ok(state)
    }

    pub fn act(&mut self, op: &str, args: &Value, rng: &mut MersenneTwister) -> FateResult<Value> {
        if self.version != 1 {
            return Err("unsupported_fate_version".into());
        }
        if op == "inspect" {
            return self.inspect(args);
        }
        let id = field(args, "request_id")?;
        if let Some(prev) = self.receipts.get(id) {
            if prev.op == op && prev.args == *args {
                return Ok(prev.result.clone());
            }
            return Err("request_id_conflict".into());
        }
        if let Some(expected) = args.get("expected_revision") {
            if expected.as_u64() != Some(self.revision) {
                return Err("stale_revision".into());
            }
        }
        let revision = self.revision.checked_add(1).ok_or("revision_overflow")?;
        let receipts = std::mem::take(&mut self.receipts);
        let mut next = self.clone();
        next.receipts = receipts;
        let mut next_rng = rng.clone();
        next.revision = revision;
        let mut result = match next.dispatch(op, args, &mut next_rng) {
            Ok(result) => result,
            Err(error) => {
                self.receipts = next.receipts;
                return Err(error);
            }
        };
        result["revision"] = json!(next.revision);
        result["ok"] = json!(true);
        next.receipts.insert(
            id.into(),
            Receipt {
                op: op.into(),
                args: args.clone(),
                result: result.clone(),
            },
        );
        *self = next;
        *rng = next_rng;
        Ok(result)
    }

    fn dispatch(&mut self, op: &str, a: &Value, rng: &mut MersenneTwister) -> FateResult<Value> {
        match op {
            "open" => self.open(a, rng),
            "open_zone" => self.open_zone(a, rng),
            "move_zone" => self.move_zone(a),
            "roll" => {
                self.check_id(a)?;
                self.roll(rng)
            }
            "invoke" => self.invoke(a, rng),
            "share_invoke" => self.share_invoke(a),
            "conclude" | "pass" => self.respond(a, op),
            "absorb" => self.absorb(a),
            "begin_conflict" => self.begin_conflict(a),
            "concede" => self.concede(a),
            "end_scene" => self.end_scene(a),
            "end_session" => self.end_session(a),
            "advance" => self.advance(a),
            "compel" => self.offer_compel(a),
            "answer_compel" => self.answer_compel(a),
            "record_fact" => self.record_fact(a),
            "record_fiction" => self.record_fiction(a),
            "start_task" => self.start_task(a),
            "tick_countdown" => self.tick_countdown(a),
            "record_event" => self.record_trigger(a),
            "close_fact" => self.close_fact(a),
            "observe" => self.observe(a),
            "learn_technique" => self.learn_technique(a),
            "alias_technique" => self.alias_technique(a),
            "recover" => self.recover_check(a, rng),
            "practice" => self.practice(a),
            _ => Err("unknown_fate_operation".into()),
        }
    }

    fn require_idle(&self) -> FateResult<()> {
        if self.pending.is_some() || self.compel.is_some() {
            return Err("decision_pending".into());
        }
        Ok(())
    }

    fn actor(&self, id: &str) -> FateResult<&FateActor> {
        self.actors.get(id).ok_or_else(|| "unknown_actor".into())
    }

    fn record(
        &mut self,
        a: &Value,
        kind: &str,
        subject: &str,
        text: &str,
        readers: BTreeSet<String>,
    ) -> FateResult<()> {
        self.events.push(History {
            revision: self.revision,
            scene: self.scene,
            session: self.session,
            id: field(a, "request_id")?.into(),
            kind: kind.into(),
            subject: subject.into(),
            text: text.into(),
            readers,
        });
        Ok(())
    }

    fn pay(&mut self, actor: &str, amount: i32) -> FateResult<()> {
        if actor != "gm" {
            self.actor(actor)?;
        }
        let points = if actor == PLAYER {
            &mut self.actors.get_mut(PLAYER).ok_or("unknown_actor")?.points
        } else {
            &mut self.gm_points
        };
        if *points < amount {
            return Err("insufficient_fate_points".into());
        }
        *points -= amount;
        Ok(())
    }
}

impl Default for FateState {
    fn default() -> Self {
        Self::from_seed(&json!({})).expect("built-in Fate character is valid")
    }
}
