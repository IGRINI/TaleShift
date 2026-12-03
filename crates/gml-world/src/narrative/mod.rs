mod facts;
mod geography;
mod resolution;
mod sheet;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::World;
pub use facts::Fact;
use resolution::Decision;
pub use resolution::Outcome;
use sheet::{normalized, prose, sheet_facts, token, Sheet};
pub use sheet::{validate_sheet, Technique, ABILITIES};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Receipt {
    op: String,
    args: Value,
    result: Value,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Practice {
    turns: BTreeSet<u64>,
    situations: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NarrativeState {
    version: u8,
    revision: u64,
    actors: BTreeMap<String, Sheet>,
    facts: BTreeMap<String, Fact>,
    #[serde(default)]
    resolved_facts: BTreeSet<String>,
    history: Vec<Decision>,
    practice: BTreeMap<String, Practice>,
    receipts: BTreeMap<String, Receipt>,
}

fn place(world: &World) -> &str {
    if !world.world_canon.player_place_id.is_empty() {
        &world.world_canon.player_place_id
    } else if !world.scene.location_id.is_empty() {
        &world.scene.location_id
    } else {
        "scene"
    }
}

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| prose(s))
        .ok_or_else(|| format!("{key} required"))
}

impl NarrativeState {
    pub fn from_seed(seed: &Value) -> Result<Self> {
        let native = seed.get("narrative").unwrap_or(seed);
        if !seed.is_object() || !native.is_object() {
            return Err("invalid narrative seed".into());
        }
        let hero = seed
            .get("player_character")
            .or_else(|| seed.get("player"))
            .or_else(|| native.get("player_character"))
            .ok_or("narrative player_character required")?;
        let mut state = Self {
            version: 1,
            revision: 0,
            actors: BTreeMap::new(),
            facts: BTreeMap::new(),
            resolved_facts: BTreeSet::new(),
            history: Vec::new(),
            practice: BTreeMap::new(),
            receipts: BTreeMap::new(),
        };
        state.add_actor("player", hero)?;
        let npcs = seed.get("npcs").or_else(|| native.get("npcs"));
        match npcs {
            None => {}
            Some(Value::Array(rows)) => {
                for row in rows {
                    state.add_npc(text(row, "id")?, row)?;
                }
            }
            Some(Value::Object(rows)) => {
                for (id, row) in rows {
                    state.add_npc(id, row)?;
                }
            }
            _ => return Err("invalid narrative NPC roster".into()),
        }
        if let Some(rows) = native.get("facts") {
            for value in rows.as_array().ok_or("narrative facts must be an array")? {
                let f: Fact = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
                f.validate()?;
                if state.facts.insert(f.id(), f).is_some() {
                    return Err("duplicate initial narrative fact".into());
                }
            }
        }
        Ok(state)
    }

    fn add_actor(&mut self, id: &str, v: &Value) -> Result<()> {
        if !token(id) || id.contains('/') || self.actors.contains_key(id) {
            return Err("invalid or duplicate actor id".into());
        }
        let sheet = Sheet::read(v)?;
        let facts = sheet_facts(v, id)?;
        self.actors.insert(id.into(), sheet);
        for f in facts {
            self.facts.insert(f.id(), f);
        }
        Ok(())
    }

    pub fn add_npc(&mut self, id: &str, v: &Value) -> Result<()> {
        if matches!(id, "world" | "gm" | "public" | "scene" | "player") {
            return Err("reserved narrative NPC id".into());
        }
        self.add_actor(id, v)
    }

    pub(crate) fn rename_actor(&mut self, id: &str, name: &Value) -> Result<()> {
        let name = name
            .as_str()
            .map(str::trim)
            .filter(|name| token(name))
            .ok_or("invalid Narrative character name")?;
        if let Some(sheet) = self.actors.get_mut(id) {
            name.clone_into(&mut sheet.name);
        }
        Ok(())
    }

    pub fn from_payload(v: Value) -> Result<Self> {
        let state: Self = serde_json::from_value(v).map_err(|e| e.to_string())?;
        if state.version != 1
            || !state.actors.contains_key("player")
            || state.revision != state.receipts.len() as u64
        {
            return Err("invalid narrative snapshot".into());
        }
        for sheet in state.actors.values() {
            let checked = Sheet::read(&json!(sheet))?;
            if checked.abilities != sheet.abilities || checked.skills != sheet.skills {
                return Err("noncanonical narrative ratings".into());
            }
        }
        for (id, f) in &state.facts {
            f.validate()?;
            if id != &f.id() {
                return Err("invalid narrative fact id".into());
            }
        }
        Ok(state)
    }

    fn sheet_view(&self, sheet: &Sheet, subject: &str, reader: &str) -> Value {
        let mut view = json!(sheet);
        view["facts"] = json!(self
            .facts
            .values()
            .filter(|f| f.subject == subject)
            .filter_map(|f| f.view(reader))
            .collect::<Vec<_>>());
        view
    }

    pub fn character_package(&self) -> Value {
        self.sheet_view(&self.actors["player"], "player", "player")
    }

    pub fn scene_facts(&self, world: &World, reader: &str) -> Vec<Value> {
        let scopes = world.narrative_scopes();
        self.facts
            .values()
            .filter(|f| {
                f.subject == "player"
                    || scopes.contains(&f.subject.as_str())
                    || world.scene.present_npcs.contains(&f.subject)
                    || world
                        .present_creature(&f.subject)
                        .is_some_and(|c| reader == "gm" || c.visible)
            })
            .filter_map(|f| f.view(reader))
            .collect()
    }

    pub fn player_view(&self, world: &World) -> Value {
        let history: Vec<_> = self
            .history
            .iter()
            .rev()
            .filter_map(|d| d.project("player"))
            .take(32)
            .collect();
        json!({"revision":self.revision,"player_character":self.character_package(),"facts":self.scene_facts(world,"player"),
            "history":history.into_iter().rev().collect::<Vec<_>>()})
    }

    pub fn scene_context(&self, world: &World) -> Value {
        let actors: BTreeMap<_, _> = world
            .scene
            .present_npcs
            .iter()
            .filter_map(|id| self.sheet(world, id).ok().map(|s| (id, s)))
            .collect();
        let mut hero = self.sheet_view(&self.actors["player"], "player", "gm");
        if let Some(site) = world.hero_origin_site() {
            hero["origin"] = json!({"place_id":site.place_id, "name":site.name});
        }
        json!({"place":place(world),"player_character":hero,"practice_turns":self.practice.iter().map(|(k,practice)|(k,practice.turns.len())).collect::<BTreeMap<_,_>>(),
            "present_npcs":actors,"scene_facts":self.scene_facts(world,"gm"),"last_decision":self.history.last().and_then(|d|d.project("gm"))})
    }

    pub fn npc_context(&self, world: &World, reader: &str) -> Value {
        json!({"known_facts":self.scene_facts(world,reader)})
    }

    pub fn known_environment(&self, subject: &str) -> BTreeMap<String, String> {
        self.facts
            .values()
            .filter(|f| {
                f.subject == subject
                    && matches!(
                        f.key.as_str(),
                        "biome" | "description" | "water" | "lighting"
                    )
                    && f.visible("player")
            })
            .map(|f| (f.key.clone(), f.text.clone()))
            .collect()
    }

    pub(crate) fn visible_facts<'a>(&'a self, reader: &'a str) -> impl Iterator<Item = &'a Fact> {
        self.facts.values().filter(move |fact| fact.visible(reader))
    }

    pub fn appearance(&self, subject: &str) -> Option<&str> {
        self.facts
            .get(&format!("{subject}/appearance"))
            .filter(|f| f.visible("player"))
            .map(|f| f.text.as_str())
    }

    pub(crate) fn npc_profile_field(&self, id: &str, field: &str) -> Option<Value> {
        match field {
            "abilities" => self.actors.get(id).map(|s| json!(s.abilities)),
            "skills" => self.actors.get(id).map(|s| json!(s.skills)),
            "current_appearance" => self.appearance(id).map(Value::from),
            "condition" => self.facts.get(&format!("{id}/condition"))
                .filter(|f| f.visible("player")).map(|f| json!(f.text)),
            _ => None,
        }
    }

    pub fn is_taken_out(&self, subject: &str) -> bool {
        self.facts.contains_key(&format!("{subject}/taken_out"))
    }

    pub fn has_resolved_condition(&self, subject: &str, key: &str) -> bool {
        self.resolved_facts.contains(&format!("{subject}/{key}"))
    }

    pub fn effective_capability(&self, world: &World, actor: &str, key: &str) -> bool {
        if let Some(suffix) = key.strip_prefix("ability.") {
            let blocked = format!("restriction.{suffix}");
            let prefix = format!("{blocked}.");
            if self
                .facts
                .values()
                .any(|f| f.subject == actor && (f.key == blocked || f.key.starts_with(&prefix)))
            {
                return false;
            }
        }
        self.facts.contains_key(&format!("{actor}/{key}"))
            || world
                .present_creature(actor)
                .is_some_and(|c| c.template.capabilities.iter().any(|known| known == key))
    }

    pub(crate) fn conditions(&self, subject: &str, reader: &str) -> Vec<&str> {
        self.facts
            .values()
            .filter(|f| {
                f.subject == subject
                    && f.visible(reader)
                    && (matches!(f.key.as_str(), "magic_fatigue" | "taken_out" | "condition")
                        || f.key.starts_with("injury.")
                        || f.key.starts_with("condition."))
            })
            .map(|f| f.text.as_str())
            .collect()
    }

    fn inspect(&self, world: &World, subject: Option<&str>) -> Result<Value> {
        let Some(subject) = subject else {
            return Ok(self.scene_context(world));
        };
        let facts: Vec<_> = self
            .facts
            .values()
            .filter(|f| f.subject == subject)
            .collect();
        if let Ok(sheet) = self.sheet(world, subject) {
            let mut view = self.sheet_view(&sheet, subject, "gm");
            if let Some(creature) = world.present_creature(subject) {
                view["size"] = json!(creature.template.size);
            }
            return Ok(view);
        }
        Ok(json!({"subject":subject,"facts":facts}))
    }

    fn enact(
        &mut self,
        world: &World,
        op: &str,
        id: &str,
        args: &Value,
        turn: u64,
    ) -> Result<Value> {
        match op {
            "resolve" => self.resolve(world, id, args.clone(), turn),
            "record_fact" => {
                let mut fact: Fact =
                    serde_json::from_value(args.get("fact").cloned().ok_or("fact required")?)
                        .map_err(|e| e.to_string())?;
                fact.validate()?;
                if fact.key == "taken_out" {
                    return Err("resolve the opposed exchange to take a participant out".into());
                }
                text(args, "reason")?;
                if fact.subject == "scene" {
                    fact.subject = place(world).into();
                }
                let known_subject = fact.subject == "world"
                    || fact.subject == place(world)
                    || self.actors.contains_key(&fact.subject)
                    || world.present_creature(&fact.subject).is_some()
                    || fact.key == "route.flight"
                        && world.world_canon.transition(&fact.subject).is_some()
                    || world.world_canon.districts.contains_key(&fact.subject)
                    || world.world_canon.settlements.contains_key(&fact.subject)
                    || world.world_canon.regions.contains_key(&fact.subject)
                    || world.world_canon.factions.contains_key(&fact.subject)
                    || world.world_canon.place(&fact.subject).is_some();
                if !known_subject {
                    return Err(
                        "unknown subject; use an existing actor, creature, place, or world".into(),
                    );
                }
                if self.facts.contains_key(&fact.id())
                    && args.get("replaces").and_then(Value::as_str)
                        != self.facts.get(&fact.id()).map(|f| f.text.as_str())
                {
                    return Err("current fact exists: supply its exact text in replaces".into());
                }
                let id = fact.id();
                self.resolved_facts.remove(&id);
                self.facts.insert(id.clone(), fact.clone());
                Ok(json!({"id":id,"fact":fact}))
            }
            "close_fact" => {
                let subject = text(args, "subject")?;
                let key = text(args, "key")?;
                let reason = text(args, "reason")?;
                let subject = if subject == "scene" {
                    place(world)
                } else {
                    subject
                };
                let id = format!("{subject}/{key}");
                let fact = self.facts.remove(&id).ok_or("no current fact")?;
                self.resolved_facts.remove(&id);
                Ok(json!({"closed":fact,"reason":reason}))
            }
            "learn_technique" => {
                let actor = args
                    .get("actor")
                    .and_then(Value::as_str)
                    .unwrap_or("player");
                let technique: Technique = serde_json::from_value(
                    args.get("technique").cloned().ok_or("technique required")?,
                )
                .map_err(|e| e.to_string())?;
                text(args, "reason")?;
                let sheet = self.actors.get_mut(actor).ok_or("unknown character")?;
                sheet.learn(technique)?;
                Ok(json!({"techniques":sheet.techniques}))
            }
            "evolve" => {
                let skill = normalized(text(args, "skill")?);
                let title = text(args, "title")?;
                if !token(title) {
                    return Err("invalid specialization title".into());
                }
                let reason = text(args, "reason")?;
                if self.practice.get(&skill).map_or(0, |p| p.turns.len()) < 3 {
                    return Err(
                        "needs three distinct consequential practice turns in this skill".into(),
                    );
                }
                let sheet = self.actors.get_mut("player").ok_or("missing player")?;
                let rating = sheet
                    .skills
                    .get_mut(&skill)
                    .ok_or("unknown practiced skill")?;
                if *rating >= 10 {
                    return Err("skill at maximum rank".into());
                }
                *rating += 1;
                sheet.specialties.insert(skill.clone(), title.into());
                self.practice.remove(&skill);
                Ok(json!({"skill":skill,"rank":rating,"title":title,"reason":reason}))
            }
            _ => Err("unknown narrative operation".into()),
        }
    }
}

impl World {
    pub fn activate_narrative(&mut self, seed: &Value) -> Result<()> {
        let mut state = NarrativeState::from_seed(seed)?;
        let here = place(self);
        for (_, mut f) in std::mem::take(&mut state.facts) {
            if f.subject == "scene" {
                f.subject = here.to_string();
            }
            if state.facts.insert(f.id(), f).is_some() {
                return Err("duplicate initial narrative fact at the opening location".into());
            }
        }
        let hero = seed
            .get("player_character")
            .or_else(|| seed.get("player"))
            .or_else(|| seed.pointer("/narrative/player_character"))
            .ok_or("missing player")?;
        self.set_native_identity(hero, &state.actors["player"].name);
        if let Some(story) = &self.story_ref {
            self.story_id.clone_from(&story.id);
        }
        self.narrative = Some(state);
        Ok(())
    }

    pub fn narrative_character_export(&self) -> Value {
        let Some(state) = &self.narrative else {
            return Value::Null;
        };
        let mut sheet = state.character_package();
        let identity = self.character_identity();
        sheet
            .as_object_mut()
            .unwrap()
            .extend(identity.as_object().unwrap().clone());
        sheet["current_appearance"] = json!(state
            .appearance("player")
            .unwrap_or(&self.player_character.current_appearance));
        sheet
    }

    pub fn narrative_character_package(&self) -> Value {
        let Some(state) = &self.narrative else {
            return Value::Null;
        };
        let mut sheet = self.character_identity();
        sheet
            .as_object_mut()
            .unwrap()
            .extend(json!(&state.actors["player"]).as_object().unwrap().clone());
        sheet["facts"] = json!(state
            .facts
            .values()
            .filter(|f| f.subject == "player" && f.travels_with_hero())
            .filter_map(|f| f.view("player"))
            .collect::<Vec<_>>());
        sheet
    }

    pub fn narrative_action(
        &mut self,
        op: &str,
        id: &str,
        args: &Value,
        turn: u64,
    ) -> Result<Value> {
        let state = self
            .narrative
            .as_ref()
            .ok_or("campaign does not use Narrative")?;
        if op == "inspect" {
            return state.inspect(self, args.get("subject").and_then(Value::as_str));
        }
        if !prose(id) || !args.is_object() {
            return Err("request id and object arguments required".into());
        }
        if let Some(receipt) = state.receipts.get(id) {
            if receipt.op == op && receipt.args == *args {
                return Ok(receipt.result.clone());
            }
            return Err("request id reused with different arguments".into());
        }
        let revision = state.revision.checked_add(1).ok_or("revision overflow")?;
        let mut next = self.narrative.take().unwrap();
        let mut result = match next.enact(self, op, id, args, turn) {
            Ok(result) => result,
            Err(error) => {
                self.narrative = Some(next);
                return Err(error);
            }
        };
        next.revision = revision;
        result["revision"] = json!(next.revision);
        next.receipts.insert(
            id.into(),
            Receipt {
                op: op.into(),
                args: args.clone(),
                result: result.clone(),
            },
        );
        self.narrative = Some(next);
        Ok(result)
    }
}
