use crate::architect_runner::{
    architect_turn, creative_mode_block, ArchitectConfig, ArchitectKind, ArchitectOutput,
    ArchitectStream, ToolApplication,
};
use gml_llm::{Backend, BackendError};
use gml_prompts::{render_prompt, PromptId};
use serde_json::{json, Map, Value};

#[derive(Clone, Copy)]
pub enum NativeStudio {
    Story,
    Character,
}

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub creative_mode: bool,
    pub mode_21_plus: bool,
}

impl Options {
    pub fn from_settings(settings: &gml_config::RuntimeSettings) -> Self {
        let values = settings.get();
        Self {
            creative_mode: settings.creative_mode_enabled(Some(&values)),
            mode_21_plus: settings.mode_21_plus(Some(&values)),
        }
    }
}

fn prompt(kind: &str) -> String {
    render_prompt(PromptId::NarrativeArchitect, json!({"kind":kind}))
        .expect("embedded narrative architect prompt")
}

fn fields(kind: NativeStudio) -> Value {
    let text = json!({"type":"string"});
    let strings = json!({"type":"array","items":text});
    let ability = json!({"type":"integer","minimum":1,"maximum":30});
    let fact = json!({"type":"object","required":["key","text"],"additionalProperties":false,"properties":{
        "subject":text,"key":text,"text":text,"readers":strings,"applies_to":strings,
        "edge":{"type":"integer"},"xp_multiplier":{"type":"integer","minimum":1},"mana":crate::rules::resource_schema(),"stamina":crate::rules::resource_schema(),
        "recovery":{"type":"string","description":"How an established condition ends. Required for a magic_fatigue fact. Omit for a lasting gift or skill."},"portable":{"type":"boolean"}
    }});
    let facts = json!({"type":"array","items":fact});
    let technique = json!({"type":"object","properties":{"name":text,"school":text,"effect":text,"aliases":strings,
        "spell_power":crate::rules::power_schema(),"exertion":crate::rules::power_schema(),"unique":{"type":"boolean","const":true,"description":"An exceptional capability with an independent effect."}},"required":["name","school","effect","unique"]});
    let mut sheet = json!({"name":text,"pronouns":text,"background":text,"origin_site_id":crate::architect_map::origin_schema(),"age":text,"physical_type":text,
        "current_appearance":text,"distinctive_features":text,"personality":text,"values":text,"equipment":strings,"inventory":strings,
        "abilities":{"type":"object","properties":{"str":ability,"dex":ability,"con":ability,"int":ability,"wis":ability,"cha":ability},"additionalProperties":false},
        "skill_types":{"type":"object","additionalProperties":crate::rules::skill_type_schema()},
        "skills":{"type":"object","additionalProperties":{"type":"integer","minimum":0,"maximum":70}},
        "facts":facts,"techniques":{"type":"array","items":technique}
    });
    sheet["wallet"] = crate::rules::coin_schema();
    sheet["equipment_slots"] = crate::economy::slots_schema(false);
    if matches!(kind, NativeStudio::Character) {
        return sheet;
    }
    let mut scene = crate::story_architect::opening_scene_schema();
    scene["properties"]["open_sky"] = json!({"type":"boolean","description":"The opening location has unobstructed sky for takeoff and landing."});
    let mut npc = sheet.clone();
    for key in ["wallet", "inventory", "equipment"] {
        npc.as_object_mut().unwrap().remove(key);
    }
    npc["equipment_slots"] = crate::economy::slots_schema(true);
    for key in [
        "id",
        "role",
        "persona",
        "habits",
        "pressure_response",
        "boundaries",
        "goals",
        "secret",
        "knowledge",
        "voice",
    ] {
        npc[key] = text.clone();
    }
    json!({"title":text,"description":text,"story_brief":text,"public_intro":text,"hidden_truth":text,
        "atlas_start_site_id":crate::architect_map::start_schema(),"public_facts":strings,"scene":scene,"npcs":{"type":"array","items":{"type":"object","properties":npc}},
        "player_character":{"anyOf":[{"type":"object","properties":sheet},{"type":"null"}]},
        "narrative":{"type":"object","properties":{"facts":facts}}
    })
}

pub fn public_character(sheet: &Value) -> Value {
    let known = fields(NativeStudio::Character);
    let mut visible = sheet.as_object().cloned().unwrap_or_default();
    visible.retain(|key, _| known.get(key).is_some());
    if let Some(facts) = visible.get_mut("facts").and_then(Value::as_array_mut) {
        facts.retain(player_knows);
        for fact in facts {
            if let Some(audience) = fact.get_mut("readers") {
                let public = audience
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|id| id == "public"));
                *audience = if public {
                    json!(["public"])
                } else {
                    json!(["player"])
                };
            }
        }
    }
    Value::Object(visible)
}

const PACKAGE_FIELDS: &[&str] = &[
    "portrait_url",
    "card_revision",
    "life_status",
    "life_status_note",
    "condition",
    "specialties",
    "ruleset_id",
];

pub fn player_sheet(sheet: &Value) -> Value {
    let mut visible = public_character(sheet);
    for &key in PACKAGE_FIELDS {
        if let Some(value) = sheet.get(key) {
            visible[key] = value.clone();
        }
    }
    visible
}

fn player_knows(fact: &Value) -> bool {
    fact.get("readers").is_none_or(|readers| {
        readers
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == "player" || id == "public"))
    })
}

pub fn merge_character(
    stored: &Value,
    before: Option<&Value>,
    patch: &Value,
) -> Result<Value, String> {
    let mut next = stored.clone();
    if !next.is_object() {
        next = json!({});
    }
    let visible = public_character(stored);
    let editable = fields(NativeStudio::Character);
    for (key, value) in patch
        .as_object()
        .ok_or("character patch must be an object")?
    {
        if editable.get(key).is_none()
            && !PACKAGE_FIELDS.contains(&key.as_str())
            && key != "portrait_reference_url"
        {
            return Err(format!("Unsupported Narrative character field: {key}"));
        }
        if let Some(before) = before {
            if before.get(key) == Some(value) {
                continue;
            }
            if before.get(key) != visible.get(key) {
                return Err(format!("Character field {key} changed during this turn"));
            }
        }
        if key == "facts" {
            let mut rows = value.as_array().ok_or("facts must be an array")?.clone();
            if before.is_none() && rows.iter().any(|f| !player_knows(f)) {
                return Err("only player-visible personal facts may be authored here".into());
            }
            for previous in stored["facts"].as_array().into_iter().flatten() {
                let updated = rows.iter_mut().find(|f| f["key"] == previous["key"]);
                if !player_knows(previous) {
                    if updated.is_some() {
                        return Err(format!(
                            "Personal fact key {} is already in use. Choose a different key.",
                            previous["key"]
                        ));
                    }
                    rows.push(previous.clone());
                } else if let Some(row) = updated {
                    if let Some(audience) = previous.get("readers") {
                        row["readers"] = audience.clone();
                    } else if !player_knows(row) {
                        row["readers"] = json!(["player"]);
                    }
                }
            }
            for row in &mut rows {
                if row.get("portable").is_none() {
                    if let Some(flag) = stored["facts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|f| f["key"] == row["key"])
                        .and_then(|f| f.get("portable"))
                    {
                        row["portable"] = flag.clone();
                    }
                }
            }
            next[key] = Value::Array(rows);
        } else {
            next[key] = value.clone();
        }
    }
    gml_world::narrative_setup::validate_draft(&next)?;
    Ok(next)
}

struct Author<'a> {
    kind: NativeStudio,
    source: &'a Value,
    instructions: String,
    references: &'a [String],
    options: Options,
    rejected_edit: std::sync::Mutex<Option<String>>,
}

impl Author<'_> {
    fn edited_draft(&self, draft: &Value, args: &Map<String, Value>) -> Result<Value, String> {
        let allowed = fields(self.kind);
        if let Some(key) = args.keys().find(|key| allowed.get(*key).is_none()) {
            return Err(format!("Unsupported Narrative draft field: {key}"));
        }
        let mut next = draft.clone();
        merge(&mut next, &Value::Object(args.clone()), "");
        match self.kind {
            NativeStudio::Character => {
                merge_character(self.source, Some(&public_character(self.source)), &next)?;
            }
            NativeStudio::Story => gml_world::narrative_setup::validate_story(&next)?,
        }
        Ok(next)
    }
}

impl ArchitectConfig for Author<'_> {
    fn system_prompt(&self) -> &str {
        &self.instructions
    }
    fn extra_system_blocks(&self) -> Vec<String> {
        let mut blocks = self.references.to_vec();
        if self.options.creative_mode {
            blocks.push(creative_mode_block(match self.kind {
                NativeStudio::Story => ArchitectKind::NarrativeStory,
                NativeStudio::Character => ArchitectKind::NarrativeCharacter,
            }));
        }
        if self.options.mode_21_plus {
            blocks.push(crate::character::character_mode_block());
        }
        blocks
    }
    fn tools(&self) -> Vec<Value> {
        vec![
            json!({"type":"function","function":{"name":"read_narrative_draft","description":"Read the current draft.","parameters":{"type":"object","properties":{}}}}),
            json!({"type":"function","function":{"name":"edit_narrative_draft","strict":false,"description":"Patch the draft. Arrays replace whole lists; omit unchanged fields. Set player_character to null to leave protagonist selection to the player.","parameters":{"type":"object","properties":fields(self.kind),"additionalProperties":false}}}),
        ]
    }
    fn normalize_draft(&self, value: &Value) -> Value {
        if matches!(self.kind, NativeStudio::Character) {
            return public_character(value);
        }
        let allowed = fields(self.kind);
        let mut data = value.as_object().cloned().unwrap_or_default();
        data.retain(|key, _| allowed.get(key).is_some());
        Value::Object(data)
    }
    fn finalize_draft(&self, draft: Value) -> Value {
        draft
    }
    fn apply_tool(
        &self,
        name: &str,
        args: &Map<String, Value>,
        draft: &mut Value,
    ) -> ToolApplication {
        let mut changed = false;
        let patch = Value::Object(args.clone());
        let visible_args = if matches!(self.kind, NativeStudio::Character) {
            public_character(&patch)
        } else {
            patch.clone()
        };
        let result = match name {
            "read_narrative_draft" => draft.to_string(),
            "edit_narrative_draft" => {
                let checked = self.edited_draft(draft, args);
                *self.rejected_edit.lock().unwrap() = checked.as_ref().err().cloned();
                match checked {
                    Ok(next) => {
                        changed = next != *draft;
                        *draft = next;
                        if changed {
                            "Changes saved."
                        } else {
                            "Draft is unchanged."
                        }
                        .into()
                    }
                    Err(error) => format!("Edit rejected: {error}. Correct the fields and retry."),
                }
            }
            _ => "Unknown tool.".into(),
        };
        ToolApplication {
            args: visible_args,
            changed,
            result,
        }
    }
}

fn merge(target: &mut Value, patch: &Value, parent: &str) {
    if parent == "equipment_slots" {
        *target = patch.clone();
        return;
    }
    if let (Some(base), Some(fields)) = (target.as_object_mut(), patch.as_object()) {
        for (key, value) in fields {
            let existing = if matches!(parent, "abilities" | "skills") {
                base.keys()
                    .find(|old| old.to_lowercase() == key.to_lowercase())
                    .unwrap_or(key)
            } else {
                key
            }
            .clone();
            merge(base.entry(existing).or_insert(Value::Null), value, key);
        }
    } else {
        *target = patch.clone();
    }
}

pub async fn turn(
    kind: NativeStudio,
    client: &dyn Backend,
    history: &[Value],
    refs: &[String],
    draft: &Value,
    message: &str,
    options: Options,
    sink: &mut (dyn ArchitectStream + Send),
) -> Result<ArchitectOutput, BackendError> {
    let instructions = prompt(match kind {
        NativeStudio::Story => "story",
        NativeStudio::Character => "character",
    });
    let author = Author {
        kind,
        source: draft,
        instructions,
        references: refs,
        options,
        rejected_edit: Default::default(),
    };
    let output = architect_turn(&author, client, history, draft, message, sink).await?;
    match author.rejected_edit.into_inner().unwrap() {
        Some(reason) => Err(BackendError(reason)),
        None => Ok(output),
    }
}

pub async fn build_seed(client: &dyn Backend, brief: &str) -> Result<Value, BackendError> {
    let messages = json!([{"role":"system","content":prompt("seed")},{"role":"user","content":brief}]);
    let seed = Value::Object(
        client
            .chat_json(&messages, Some(false), gml_types::Role::Gm.as_str())
            .await?,
    );
    gml_world::narrative_setup::validate_story(&seed).map_err(BackendError)?;
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_story_paths_ask_for_playable_npcs_without_rewriting_the_hero() {
        let draft = fields(NativeStudio::Story);
        let npc = &draft["npcs"]["items"]["properties"];
        for key in [
            "personality",
            "values",
            "habits",
            "pressure_response",
            "boundaries",
            "voice",
            "goals",
        ] {
            assert_eq!(npc[key]["type"], "string", "{key}");
        }
        for kind in ["seed", "story"] {
            let system = prompt(kind);
            assert!(system.contains("playable disposition"));
            assert!(system.contains("pressure_response"));
        }
        assert!(!prompt("character").contains("playable disposition"));
        assert!(fields(NativeStudio::Character)
            .get("pressure_response")
            .is_none());
    }

    #[test]
    fn replacing_equipment_releases_previously_occupied_hands() {
        let mut sheet = json!({"name":"Ada","equipment":["Bow"],"equipment_slots":{"both_hands":"Bow"}});
        let next = json!({"equipment":["Blade","Shield"], "equipment_slots":{"main_hand":"Blade","off_hand":"Shield"}});
        merge(&mut sheet, &next, "");
        assert_eq!(sheet["equipment_slots"], next["equipment_slots"]);
        let cleared = merge_character(&sheet, None, &json!({"equipment":[],"equipment_slots":{}})).unwrap();
        assert_eq!(cleared["equipment"], json!([]));
        assert_eq!(cleared["equipment_slots"], json!({}));
    }

    #[test]
    fn edits_to_existing_ratings_accept_another_case_and_preserve_unmentioned_skills() {
        let mut sheet =
            json!({"name":"Sedge","abilities":{"STR":12},"skills":{"Ferrying":3,"tracking":2}});
        merge(
            &mut sheet,
            &json!({"abilities":{"str":14},"skills":{"ferrying":4}}),
            "",
        );
        assert_eq!(sheet["abilities"], json!({"STR":14}));
        assert_eq!(sheet["skills"], json!({"Ferrying":4,"tracking":2}));
        assert!(gml_world::narrative::validate_sheet(&sheet).is_ok());
    }
}
