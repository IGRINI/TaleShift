use crate::bestiary::{BestiaryCatalog, CreatureTemplate};
use crate::World;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

mod loot;
use loot::DefeatLoot;

fn image_digest(template: &CreatureTemplate) -> Result<Arc<str>, String> {
    if template.image.is_empty() {
        return Ok(Arc::from(""));
    }
    let (_, bytes) = crate::bestiary::image_bytes(&template.image)?;
    Ok(Arc::from(format!("{:x}", Sha256::digest(bytes))))
}

#[derive(Clone, Debug)]
pub struct CreatureInstance {
    pub id: String,
    pub name: String,
    pub template: Arc<CreatureTemplate>,
    pub place_id: String,
    pub visible: bool,
    pub condition: String,
    pub active: bool,
    loot: Option<DefeatLoot>,
    image_digest: Arc<str>,
    observed: bool,
    awaiting_portrait: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spawn {
    id: String,
    template_id: String,
    name: Option<String>,
    #[serde(default)]
    condition: String,
    visible: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    id: String,
    condition: Option<String>,
    visible: Option<bool>,
    active: Option<bool>,
    transition: Option<Transition>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Transition {
    Reveal,
    Hide,
    Withdraw,
    Return,
    TakenOut,
}

impl Change {
    fn apply_narrative_transition(
        &mut self,
        state: &crate::narrative::NarrativeState,
        creature: &CreatureInstance,
    ) -> Result<(), String> {
        if self.condition.is_some() || self.visible.is_some() || self.active.is_some() {
            return Err("Use a named encounter transition. Use narrative_action for an injury, physical condition, or opposed outcome.".into());
        }
        let transition = self
            .transition
            .ok_or("Narrative encounter update requires a transition")?;
        if transition == Transition::Return {
            if creature.active
                || state.is_taken_out(&self.id)
                || state.has_resolved_condition(&self.id, "condition.withdrawal")
            {
                return Err("Return requires an absent creature whose withdrawal and taken_out conditions have ended".into());
            }
            self.active = Some(true);
            self.visible = Some(true);
            return Ok(());
        }
        if !creature.active {
            return Err("Creature already left the encounter".into());
        }
        match transition {
            Transition::Reveal => {
                if state.has_resolved_condition(&self.id, "condition.hidden") {
                    return Err("Close condition.hidden before revealing this creature".into());
                }
                self.visible = Some(true);
            }
            Transition::Hide | Transition::Withdraw => {
                let key = if transition == Transition::Hide {
                    "condition.hidden"
                } else {
                    "condition.withdrawal"
                };
                if creature.template.aggression >= 2 && !state.has_resolved_condition(&self.id, key)
                {
                    return Err(format!(
                        "Resolve an exchange establishing {key} for this confrontational creature"
                    ));
                }
                if transition == Transition::Hide {
                    self.visible = Some(false);
                } else {
                    self.active = Some(false);
                }
            }
            Transition::TakenOut => {
                if !state.is_taken_out(&self.id) {
                    return Err("A decisive opposed outcome must establish taken_out first".into());
                }
                self.active = Some(false);
            }
            Transition::Return => unreachable!(),
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct SavedCreature {
    id: String,
    name: String,
    template_id: String,
    place_id: String,
    visible: bool,
    condition: String,
    active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    loot: Option<DefeatLoot>,
    #[serde(default)]
    observed: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    awaiting_portrait: bool,
}

#[derive(Deserialize)]
struct Archive {
    templates: BTreeMap<String, CreatureTemplate>,
    instances: Vec<SavedCreature>,
    #[serde(default)]
    template_version: u8,
}

pub fn valid_instance_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        && !matches!(id, "player" | "scene" | "world" | "gm" | "public")
}

fn validate_text(value: &str, max: usize) -> Result<(), String> {
    if value.chars().count() > max || value.contains('\0') {
        return Err("Invalid creature text".into());
    }
    Ok(())
}

impl CreatureInstance {
    pub fn from_template(
        id: &str,
        name: &str,
        place: &str,
        template: Arc<CreatureTemplate>,
        visible: bool,
    ) -> Result<Self, String> {
        let digest = image_digest(&template)?;
        Ok(Self::at_place(id, name, place, template, visible, digest))
    }

    fn at_place(
        id: &str,
        name: &str,
        place: &str,
        template: Arc<CreatureTemplate>,
        visible: bool,
        image_digest: Arc<str>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            place_id: place.into(),
            template,
            visible,
            observed: visible,
            awaiting_portrait: false,
            active: true,
            loot: None,
            condition: String::new(),
            image_digest,
        }
    }

    fn fate_sheet(&self) -> Value {
        let mut skills = BTreeMap::<String, u8>::new();
        for (skill, ability) in [
            ("Physique", "str"),
            ("Athletics", "dex"),
            ("Notice", "wis"),
            ("Will", "cha"),
        ] {
            let score = self.template.abilities[ability]
                .saturating_sub(10)
                .div_ceil(2)
                .min(8);
            skills.insert(skill.to_owned(), score);
        }
        for (name, rank) in &self.template.skills {
            let key = skills
                .keys()
                .find(|existing| existing.eq_ignore_ascii_case(name))
                .cloned()
                .unwrap_or_else(|| name.clone());
            skills
                .entry(key)
                .and_modify(|score| *score = (*score).max((*rank).min(8)))
                .or_insert((*rank).min(8));
        }
        json!({"name":self.name,"skills":skills,"aspects":[],"minor":self.template.strength<=3})
    }

    fn summary(&self) -> Value {
        let approach = match (self.template.aggression, self.template.initiative) {
            (3.., 3..) => "initiates hostilities when the template's trigger is met",
            (0..=1, _) => "avoids a fight; follow its stated behavior",
            (_, 3..) => "acts first on noticing contact according to its behavior",
            _ => "responds according to its behavior",
        };
        json!({"id":self.id,"template_id":self.template.id,"name":self.name,
            "description":self.template.description.chars().take(240).collect::<String>(),"size":self.template.size,
            "condition":self.condition,"visible":self.visible,"can_speak":self.template.can_speak,
            "intelligence":self.template.intelligence,"aggression":self.template.aggression,
            "initiative":self.template.initiative,"behavior":self.template.behavior,"strength":self.template.strength,
            "creature_type":self.template.creature_type,"loot_type":self.template.loot_type,
            "loot_quality":self.template.loot_quality,"loot_notes":self.template.loot_notes,
            "contact":approach,"capabilities":self.template.capabilities})
    }

    fn portrait_url(&self) -> String {
        if self.image_digest.is_empty() {
            String::new()
        } else {
            format!("/encounter-art/{}", self.image_digest)
        }
    }

    fn public_view(&self) -> Value {
        let image = self.portrait_url();
        let mut row = json!({"id":self.id,"template_id":self.template.id,"name":self.name,
            "description":self.template.description,"size":self.template.size,"image":image,"condition":self.condition});
        if self.awaiting_portrait {
            row["image_pending"] = json!(true);
        }
        row
    }
}

impl World {
    pub fn pending_creature_portraits(&self) -> impl Iterator<Item = &str> {
        self.creatures
            .values()
            .filter(|c| c.awaiting_portrait)
            .map(|c| c.template.id.as_str())
    }

    pub fn observed_creature_portrait(&self, id: &str, species: &str) -> Option<String> {
        let creature = self.creatures.get(id)?;
        (creature.observed && !creature.awaiting_portrait && creature.template.id == species)
            .then(|| creature.portrait_url())
    }

    pub fn finish_creature_portrait(&mut self, species: &str, image: String) -> Result<(), String> {
        let mut waiting = self
            .creatures
            .values_mut()
            .filter(|c| c.awaiting_portrait && c.template.id == species);
        let Some(first) = waiting.next() else {
            return Ok(());
        };
        let mut template = (*first.template).clone();
        template.image = image;
        let digest = image_digest(&template)?;
        let template = Arc::new(template);
        for creature in std::iter::once(first).chain(waiting) {
            creature.image_digest = digest.clone();
            creature.template = template.clone();
            creature.awaiting_portrait = false;
        }
        Ok(())
    }

    fn occupied_encounter_id(&self, id: &str) -> bool {
        let canon = &self.world_canon;
        id == self.encounter_place_id()
            || id == self.scene.scene_id
            || id == self.scene.location_id
            || self.npcs.contains_key(id)
            || canon.actors.contains_key(id)
            || canon.places.contains_key(id)
            || canon.regions.contains_key(id)
            || canon.settlements.contains_key(id)
            || canon.districts.contains_key(id)
            || canon.transitions.contains_key(id)
            || canon.factions.contains_key(id)
            || canon.travel_networks.contains_key(id)
            || canon.travel_anchors.contains_key(id)
            || canon.travel_accesses.contains_key(id)
            || canon.travel_links.contains_key(id)
    }

    pub fn encounter_place_id(&self) -> &str {
        if self.world_canon.player_place_id.is_empty() {
            &self.scene.location_id
        } else {
            &self.world_canon.player_place_id
        }
    }

    pub fn present_creature(&self, id: &str) -> Option<&CreatureInstance> {
        self.creatures
            .get(id)
            .filter(|c| c.active && c.place_id == self.encounter_place_id())
    }

    pub fn observed_creature_images(&self) -> BTreeMap<&str, &str> {
        self.creatures
            .values()
            .filter(|c| c.observed && !c.image_digest.is_empty())
            .map(|c| (c.image_digest.as_ref(), c.template.image.as_str()))
            .collect()
    }

    pub fn legacy_creature_image(
        &mut self,
        id: &str,
        template_id: &str,
        image: &str,
    ) -> Option<String> {
        let instance = self.creatures.get_mut(id)?;
        if instance.template.id != template_id
            || instance.image_digest.is_empty()
            || instance.template.image != image
        {
            return None;
        }
        instance.observed = true;
        Some(format!("/encounter-art/{}", instance.image_digest))
    }

    pub fn local_creatures(&self, public: bool) -> Vec<Value> {
        self.creatures
            .values()
            .filter(|c| {
                c.active && c.place_id == self.encounter_place_id() && (!public || c.visible)
            })
            .map(|c| {
                let mut row = if public { c.public_view() } else { c.summary() };
                if let Some(state) = &self.narrative {
                    let conditions = state.conditions(&c.id, if public { "player" } else { "gm" });
                    if !conditions.is_empty() {
                        row["conditions"] = json!(conditions);
                    }
                }
                row
            })
            .collect()
    }

    pub fn encounter_context(&self) -> String {
        format!("CURRENT ENCOUNTER at {} (GM only). Inspect individuals with bestiary encounter. When an enemy is defeated, use bestiary defeat to resolve its loot under the world rules before narrating rewards. Creatures: {}",
            self.encounter_place_id(), json!(self.local_creatures(false)))
    }

    pub(crate) fn creature_observations(&self, witness: &str) -> Vec<Value> {
        let here = self.encounter_place_id();
        self.creatures.values()
            .filter(|creature| creature.active && creature.visible && creature.place_id==here)
            .map(|creature| {
                let mut observed=json!({"name":creature.name,"appearance":creature.template.description,"size":creature.template.size,
                    "condition":creature.condition});
                if let Some(state)=&self.narrative {
                    let known=state.conditions(&creature.id,witness);
                    if !known.is_empty() {observed["known_conditions"]=json!(known);}
                }
                observed
            }).collect()
    }

    pub fn seed_creatures(
        &mut self,
        seed: &Value,
        catalog: &dyn BestiaryCatalog,
    ) -> Result<(), String> {
        if let Some(rows) = seed.pointer("/scene/creatures") {
            self.spawn_creatures(rows, catalog)?;
        }
        Ok(())
    }

    pub fn spawn_creatures(
        &mut self,
        rows: &Value,
        catalog: &dyn BestiaryCatalog,
    ) -> Result<Vec<String>, String> {
        let rows: Vec<Spawn> = serde_json::from_value(rows.clone()).map_err(|e| e.to_string())?;
        let place = self.encounter_place_id();
        if place.is_empty() && !rows.is_empty() {
            return Err("Creatures need a current location".into());
        }
        let scope = self
            .world_ref
            .as_ref()
            .map_or("", |world| world.id.as_str());
        let mut staged = BTreeMap::new();
        let mut ids = BTreeSet::new();
        let mut templates: BTreeMap<_, _> = self
            .creatures
            .values()
            .map(|c| {
                (
                    c.template.id.clone(),
                    (
                        c.template.clone(),
                        c.image_digest.clone(),
                        c.awaiting_portrait,
                    ),
                )
            })
            .collect();
        for row in &rows {
            if !valid_instance_id(&row.id)
                || !crate::bestiary::valid_id(&row.template_id)
                || self.occupied_encounter_id(&row.id)
                || !ids.insert(&row.id)
            {
                return Err(format!(
                    "Invalid or duplicate encounter creature id: {}",
                    row.id
                ));
            }
            validate_text(&row.condition, 1024)?;
            if let Some(name) = &row.name {
                validate_text(name, 180)?;
            }
            if let Some(existing) = self.creatures.get(&row.id) {
                if existing.place_id != place
                    || existing.template.id != row.template_id
                    || !existing.active
                {
                    return Err(format!(
                        "Creature id {} already belongs to an encounter",
                        row.id
                    ));
                }
                continue;
            }
            let (template, image_digest, awaiting_portrait) =
                match templates.get(row.template_id.as_str()) {
                    Some(artwork) => artwork.clone(),
                    None => {
                        let (value, pending) = catalog
                            .for_encounter(scope, &row.template_id)?
                            .ok_or_else(|| {
                                format!(
                                    "Unknown creature template in this world: {}",
                                    row.template_id
                                )
                            })?;
                        let hash = image_digest(&value)?;
                        let entry = (Arc::new(value), hash, pending);
                        templates.insert(row.template_id.clone(), entry.clone());
                        entry
                    }
                };
            let name = row
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&template.name)
                .to_owned();
            let mut creature = CreatureInstance::at_place(
                &row.id,
                &name,
                place,
                template,
                row.visible.unwrap_or(true),
                image_digest,
            );
            creature.condition.clone_from(&row.condition);
            creature.awaiting_portrait = awaiting_portrait;
            staged.insert(row.id.clone(), creature);
        }
        if let Some(fate) = self.fate.as_mut() {
            fate.add_encounter_actors(
                staged
                    .values()
                    .map(|creature| (creature.id.as_str(), creature.fate_sheet())),
            )?;
        }
        self.creatures.extend(staged);
        Ok(rows.into_iter().map(|row| row.id).collect())
    }

    pub fn change_creatures(&mut self, rows: &Value) -> Result<Vec<String>, String> {
        let mut changes: Vec<Change> =
            serde_json::from_value(rows.clone()).map_err(|e| e.to_string())?;
        let mut ids = BTreeSet::new();
        for change in &mut changes {
            let Some(creature) = self
                .creatures
                .get(&change.id)
                .filter(|c| c.place_id == self.encounter_place_id())
            else {
                return Err(format!(
                    "Creature is absent from the current encounter: {}",
                    change.id
                ));
            };
            if let Some(state) = &self.narrative {
                change.apply_narrative_transition(state, creature)?;
            } else if change.transition.is_some() {
                return Err("Named encounter transitions belong to Narrative; use visible, active or condition in this campaign".into());
            }
            if !ids.insert(change.id.clone()) || !(creature.active || change.active == Some(true)) {
                return Err(format!(
                    "Creature is repeated or absent from the current encounter: {}",
                    change.id
                ));
            }
            if let Some(condition) = &change.condition {
                validate_text(condition, 1024)?;
            }
        }
        for change in &changes {
            let creature = self
                .creatures
                .get_mut(&change.id)
                .expect("validated encounter creature");
            if let Some(condition) = &change.condition {
                creature.condition.clone_from(condition);
            }
            if let Some(visible) = change.visible {
                creature.visible = visible;
                creature.observed |= visible;
            }
            if let Some(active) = change.active {
                creature.active = active;
            }
        }
        Ok(changes.into_iter().map(|change| change.id).collect())
    }

    pub(crate) fn check_creature_participants(&self, op: &str, args: &Value) -> Result<(), String> {
        if self.creatures.is_empty()
            || !matches!(op, "open" | "open_zone" | "begin_conflict" | "move_zone")
        {
            return Ok(());
        }
        let solo = ["actor", "opponent", "first"]
            .into_iter()
            .filter_map(|key| args[key].as_str());
        let groups = ["participants", "targets", "helpers"]
            .into_iter()
            .filter_map(|key| args[key].as_array())
            .flatten()
            .filter_map(|entry| entry.as_str().or_else(|| entry["id"].as_str()));
        for id in solo.chain(groups) {
            if self.creatures.contains_key(id)
                && !self.present_creature(id).is_some_and(|c| c.visible)
            {
                return Err("bestiary_opponent_not_present_or_visible".to_string());
            }
        }
        Ok(())
    }

    pub fn saved_creatures(&self) -> Value {
        let mut templates = BTreeMap::new();
        let mut instances = Vec::new();
        for creature in self.creatures.values() {
            templates.insert(&creature.template.id, creature.template.as_ref());
            instances.push(SavedCreature {
                id: creature.id.clone(),
                name: creature.name.clone(),
                template_id: creature.template.id.clone(),
                place_id: creature.place_id.clone(),
                visible: creature.visible,
                condition: creature.condition.clone(),
                active: creature.active,
                loot: creature.loot.clone(),
                observed: Some(creature.observed),
                awaiting_portrait: creature.awaiting_portrait,
            });
        }
        json!({"templates":templates,"instances":instances,"art_version":1,"template_version":1})
    }

    pub fn restore_creatures(&mut self, saved: &Value) -> Result<(), String> {
        let archive: Archive = serde_json::from_value(saved.clone()).map_err(|e| e.to_string())?;
        let mut templates = BTreeMap::new();
        let legacy_starters = (archive.template_version == 0).then(crate::bestiary::starter_pack);
        for (id, mut template) in archive.templates {
            if id != template.id {
                return Err("Invalid saved creature template".into());
            }
            template.validate()?;
            template.confirm_size();
            if let Some(starters) = legacy_starters
                .as_ref()
                .filter(|_| template.capabilities.is_empty())
            {
                if let Some(builtin) = starters
                    .creatures
                    .iter()
                    .find(|c| c.id == id && !c.capabilities.is_empty())
                {
                    let mut old = builtin.clone();
                    old.capabilities.clear();
                    old.image.clone_from(&template.image);
                    old.match_missing_loot_fields(&template);
                    if old == template {
                        template.capabilities.clone_from(&builtin.capabilities);
                    }
                }
            }
            let hash = image_digest(&template)?;
            templates.insert(id, (Arc::new(template), hash));
        }
        let mut instances = BTreeMap::new();
        for row in archive.instances {
            if !valid_instance_id(&row.id)
                || row.place_id.trim().is_empty()
                || instances.contains_key(&row.id)
                || self.occupied_encounter_id(&row.id)
            {
                return Err("Invalid saved encounter creature".into());
            }
            validate_text(&row.name, 180)?;
            validate_text(&row.condition, 1024)?;
            let (template, image_digest) = templates
                .get(&row.template_id)
                .ok_or("Missing saved creature template")?
                .clone();
            let mut creature = CreatureInstance::at_place(
                &row.id,
                &row.name,
                &row.place_id,
                template,
                row.visible,
                image_digest,
            );
            creature.observed = row.observed.unwrap_or(row.visible);
            creature.awaiting_portrait =
                row.awaiting_portrait && creature.template.image.is_empty();
            creature.condition = row.condition;
            creature.active = row.active;
            creature.loot = row.loot;
            instances.insert(row.id, creature);
        }
        self.creatures = instances;
        Ok(())
    }
}
