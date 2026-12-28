mod concentration;
mod defenses;
mod downtime;
mod exchanges;
mod facts;
mod geography;
mod magic;
mod progression;
mod resolution;
mod resources;
mod sheet;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::World;
pub use facts::Fact;
use progression::Practice;
use resolution::Decision;
pub use resolution::Outcome;
pub use resources::{Power, ResourceGift};
use sheet::{prose, sheet_facts, token, Sheet};
pub use sheet::{validate_sheet, Technique, ABILITIES};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Receipt {
    op: String,
    args: Value,
    result: Value,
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    reserves: BTreeMap<resources::Resource, resources::Reserve>,
    #[serde(
        default,
        skip_serializing_if = "concentration::Concentration::is_empty"
    )]
    concentration: concentration::Concentration,
    #[serde(default, skip_serializing_if = "exchanges::Exchanges::is_empty")]
    exchanges: exchanges::Exchanges,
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
            reserves: BTreeMap::new(),
            concentration: Default::default(),
            exchanges: Default::default(),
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
        state.prepare_schools();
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
        let mut state: Self = serde_json::from_value(v).map_err(|e| e.to_string())?;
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
        for (&resource, reserve) in &state.reserves {
            reserve.validate(resource)?;
        }
        state.restore_legacy_defeats();
        state.restore_legacy_gains();
        state.prepare_schools();
        state.validate_concentration()?;
        state.exchanges.validate()?;
        Ok(state)
    }

    fn sheet_view(&self, sheet: &Sheet, subject: &str, reader: &str) -> Value {
        let mut view = json!(sheet);
        if subject == "player" {
            view["skill_progress"] = self.progress_for(reader);
        }
        let facts = self.facts.values().filter(|f| f.subject == subject);
        view["facts"] = Value::Array(self.fact_views(facts, reader));
        view
    }

    pub fn character_package(&self) -> Value {
        self.sheet_view(&self.actors["player"], "player", "player")
    }

    pub fn scene_facts(&self, world: &World, reader: &str) -> Vec<Value> {
        let scopes = world.narrative_scopes();
        let facts = self.facts.values().filter(|f| {
            f.subject == "player"
                || scopes.contains(&f.subject.as_str())
                || world.scene.present_npcs.contains(&f.subject)
                || world
                    .present_creature(&f.subject)
                    .is_some_and(|c| reader == "gm" || c.visible)
        });
        self.fact_views(facts, reader)
    }

    pub fn player_view(&self, world: &World) -> Value {
        let history: Vec<_> = self
            .history
            .iter()
            .rev()
            .filter_map(|d| d.project("player"))
            .take(32)
            .collect();
        let mut player = self.character_package();
        player["wallet"] = json!(world.player_character.wallet);
        player["equipment"] = json!(world.player_character.equipment);
        player["equipment_slots"] = json!(world.player_character.equipment_slots);
        self.show_resources(world, "player", &mut player);
        self.show_concentration("player", &mut player);
        json!({"revision":self.revision,"player_character":player,"facts":self.scene_facts(world,"player"),
            "exchanges":self.exchange_view(world, "player"),
            "history":history.into_iter().rev().collect::<Vec<_>>()})
    }

    pub fn scene_context(&self, world: &World) -> Value {
        let actors: BTreeMap<_, _> = world
            .scene
            .present_npcs
            .iter()
            .filter_map(|id| {
                let mut actor = json!(self.sheet(world, id).ok()?);
                if let Some(npc) = world.npcs.get(id).filter(|n| !n.equipment_slots.is_empty()) {
                    actor["equipment_slots"] = json!(npc.equipment_slots);
                }
                Some((id, actor))
            })
            .collect();
        let mut hero = self.sheet_view(&self.actors["player"], "player", "gm");
        self.show_possessions(world, &mut hero);
        self.show_resources(world, "gm", &mut hero);
        self.show_concentration("gm", &mut hero);
        if let Some(site) = world.hero_origin_site() {
            hero["origin"] = json!({"place_id":site.place_id, "name":site.name});
        }
        json!({"place":place(world),"player_character":hero,
            "exchanges":self.exchange_view(world, "gm"),
            "present_npcs":actors,"scene_facts":self.scene_facts(world,"gm"),"last_decision":self.history.last().and_then(|d|d.project("gm"))})
    }

    pub fn exchange_view(&self, world: &World, reader: &str) -> Vec<Value> {
        self.exchanges.view(world, self, reader)
    }

    fn show_concentration(&self, reader: &str, hero: &mut Value) {
        let view = self.concentration_view(reader);
        if !view.is_null() {
            hero["concentration"] = view;
        }
    }

    fn show_possessions(&self, world: &World, hero: &mut Value) {
        let pc = &world.player_character;
        hero["wallet"] = json!(pc.wallet);
        hero["inventory"] = json!(pc.inventory);
        hero["equipment"] = json!(pc.equipment);
        hero["equipment_slots"] = json!(pc.equipment_slots);
        hero["current_appearance"] =
            json!(world.visual_appearance("player", &pc.current_appearance));
        let goods = world.economy_summary();
        if !goods.is_empty() {
            hero["goods"] = json!(goods);
        }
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
            "condition" => self
                .facts
                .get(&format!("{id}/condition"))
                .filter(|f| f.visible("player"))
                .map(|f| json!(f.text)),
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
            if subject == "player" {
                self.show_resources(world, "gm", &mut view);
                self.show_concentration("gm", &mut view);
                self.show_possessions(world, &mut view);
            } else if let Some(npc) = world.npcs.get(subject) {
                view["equipment_slots"] = json!(npc.equipment_slots);
            }
            if let Some(creature) = world.present_creature(subject) {
                view["size"] = json!(creature.template.size);
                view["defenses"] = json!(self.creature_defenses(world, subject));
                view["exchange"] = self
                    .exchange_view(world, "gm")
                    .into_iter()
                    .find(|row| row["creature_id"] == subject)
                    .unwrap_or(Value::Null);
            }
            return Ok(view);
        }
        let mut view = json!({"subject":subject,"facts":facts});
        if let Some(place) = world.world_canon.place(subject).filter(|p| p.is_visited()) {
            view["name"] = json!(place.name);
            view["kind"] = json!(place.kind);
            view["description"] = json!(place.default_description);
            view["open_sky"] = json!(place.sky_access());
            let canon = &world.world_canon;
            if let (Some(atlas), Some(from), Some(to)) = (
                &canon.atlas,
                canon.atlas_hex_for_place(&canon.player_place_id),
                canon.atlas_hex_for_place(subject),
            ) {
                view["direct_hex_km"] =
                    json!(u32::from(from.distance(to)) * u32::from(atlas.settings.km_per_hex));
            }
        }
        Ok(view)
    }

    fn action_costs(
        &self,
        now: u64,
        op: &str,
        action: &mut Value,
        turn: u64,
    ) -> Result<resources::Charges> {
        if op != "resolve" || action["exchange"] != "defend" {
            return self.prepare_costs(now, op, action, turn);
        }
        if action["opponent"] != "player" || action["actor"].as_str().is_none_or(|a| a == "player")
        {
            return Err("defend requires an attacker acting against the player".into());
        }
        let mut defense = json!({"skill":action["opposition_skill"]});
        for field in ["spell_power", "casts", "exertion", "repetitions"] {
            if let Some(value) = action.as_object_mut().unwrap().remove(field) {
                defense[field] = value;
            }
        }
        self.prepare_costs(now, op, &mut defense, turn)
    }

    fn enact(
        &mut self,
        world: &World,
        op: &str,
        id: &str,
        args: &Value,
        turn: u64,
        spent: u64,
    ) -> Result<Value> {
        match op {
            "resolve" => self.resolve(world, id, args.clone(), turn, spent),
            "release_concentration" => self.release_concentration(args),
            "practice" => self.train(world, args.clone(), turn, spent),
            "use_skill" => {
                text(args, "reason")?;
                let skill = self.actors["player"].skill_key(text(args, "skill")?);
                let mut result = json!({});
                let activity = progression::Activity {
                    minutes: None,
                    with_teacher: false,
                    challenge: false,
                    spent,
                };
                self.credit(world, &skill, turn, activity, &mut result);
                Ok(result)
            }
            "classify_skill" => {
                let actor = args
                    .get("actor")
                    .and_then(Value::as_str)
                    .unwrap_or("player");
                let sheet = self.actors.get_mut(actor).ok_or("unknown character")?;
                let name = text(args, "skill")?;
                if !sheet::skill_name(name) {
                    return Err("invalid skill name".into());
                }
                let key = sheet.skill_key(name);
                let kind: sheet::SkillType = serde_json::from_value(args["skill_type"].clone())
                    .map_err(|e| e.to_string())?;
                sheet.check_school(&key, Some(kind), None)?;
                sheet.skills.entry(key.clone()).or_default();
                sheet.skill_types.insert(key.clone(), kind);
                Ok(json!({"skill":key,"skill_type":kind}))
            }
            "record_fact" => {
                let mut fact: Fact =
                    serde_json::from_value(args.get("fact").cloned().ok_or("fact required")?)
                        .map_err(|e| e.to_string())?;
                fact.normalize_defeat_key();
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
                if !technique.unique {
                    return Err("Only a unique capability with an independent effect may set technique.unique=true. Use practice with the main skill and focus for a drill or ordinary variation.".into());
                }
                let sheet = self.actors.get_mut(actor).ok_or("unknown character")?;
                sheet.learn(technique)?;
                Ok(json!({"techniques":sheet.techniques}))
            }
            "evolve" => {
                Err("Skill levels and evolution are automatic. Inspect skill_progress.".into())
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
        if let Some(open) = seed.pointer("/scene/open_sky").and_then(Value::as_bool) {
            if let Some(place) = self
                .world_canon
                .places
                .get_mut(&self.world_canon.player_place_id)
            {
                place.set_open_sky(open);
            }
        }
        if let Some(story) = &self.story_ref {
            self.story_id.clone_from(&story.id);
        }
        state.sync_resources(self);
        self.narrative = Some(state);
        Ok(())
    }

    pub fn narrative_character_export(&self) -> Value {
        let Some(state) = &self.narrative else {
            return Value::Null;
        };
        let mut sheet = state.character_package();
        state.show_resources(self, "player", &mut sheet);
        self.economy.project_narrative(&mut sheet);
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
        sheet["equipment_slots"] = json!(self.player_character.equipment_slots);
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
        if op != "resolve"
            && ["exchange", "effect", "opponent", "stakes"]
                .iter()
                .any(|k| args.get(k).is_some())
        {
            return Err("use resolve for opposition, combat effects and stakes".into());
        }
        if state.is_taken_out("player") && matches!(op, "use_skill" | "practice") {
            return Err("the player cannot act while taken out".into());
        }
        let revision = state.revision.checked_add(1).ok_or("revision overflow")?;
        let mut action = args.clone();
        let ammunition = action.as_object_mut().unwrap().remove("ammo");
        let ammunition = if let Some(ammunition) = ammunition {
            if !matches!(op, "resolve" | "practice" | "use_skill")
                || action.get("actor").is_some_and(|actor| actor != "player")
                    && !(op == "resolve"
                        && action["exchange"] == "defend"
                        && action["opponent"] == "player")
            {
                return Err(
                    "ammo is available for player resolve, practice and use_skill actions".into(),
                );
            }
            let request: crate::economy::AmmunitionUse =
                serde_json::from_value(ammunition).map_err(|error| error.to_string())?;
            Some(self.prepare_ammunition(request)?)
        } else {
            None
        };
        let blend = state.combined_skill(op, &action)?;
        let mut next = self.narrative.take().unwrap();
        let discovery = if let Some(key) = blend {
            action.as_object_mut().unwrap().remove("combine_with");
            action["skill"] = json!(key);
            next.actors
                .get_mut("player")
                .unwrap()
                .discover(&key)
                .then_some(key)
        } else {
            None
        };
        let previous_reserves = next.reserves.clone();
        let attempt = next
            .action_costs(
                self.time.absolute_minutes.max(0) as u64,
                op,
                &mut action,
                turn,
            )
            .and_then(|charge| {
                let plan = next.plan_concentration(op, args, &charge)?;
                action.as_object_mut().unwrap().remove("concentration");
                next.sync_resources(self);
                let mut result = next.enact(self, op, id, &action, turn, charge.spent())?;
                next.commit_concentration(plan, &mut result);
                Ok((result, charge))
            });
        let (mut result, charge) = match attempt {
            Ok(result) => result,
            Err(error) => {
                if let Some(key) = &discovery {
                    let hero = next.actors.get_mut("player").unwrap();
                    hero.skills.remove(key);
                    hero.skill_types.remove(key);
                }
                next.reserves = previous_reserves;
                self.narrative = Some(next);
                return Err(error);
            }
        };
        if discovery.is_some() {
            result["practice"]["discovered"] = json!(true);
        }
        next.apply_costs(self, charge, &mut result);
        if let Some(spend) = ammunition {
            result["ammo"] = self.spend_ammunition(spend);
            self.player_character.card_revision += 1;
        }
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
