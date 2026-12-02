mod facts;

use crate::narrative::{validate_sheet, NarrativeState};
use facts::{token, FactImport};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

fn select(source: &Value, fields: &[&str]) -> Value {
    Value::Object(
        fields
            .iter()
            .filter_map(|&key| source.get(key).map(|v| (key.to_owned(), v.clone())))
            .collect(),
    )
}

fn display_label(label: &str) -> String {
    label
        .trim()
        .chars()
        .take(180)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn generated(key: &str, text: &str) -> Value {
    json!({"key":key,"text":text,"portable":true})
}

fn append_technique(card: &mut Value, technique: &Value) -> Result<(), String> {
    let list = card
        .as_object_mut()
        .ok_or("invalid legacy character")?
        .entry("techniques")
        .or_insert_with(|| json!([]));
    list.as_array_mut()
        .ok_or("invalid legacy techniques")?
        .push(technique.clone());
    Ok(())
}

pub fn convert_sheet(sheet: &mut Value, id: &str) -> Result<(), String> {
    let mut import = FactImport::new(sheet);
    import_sheet(sheet, id, &mut import)
}

fn import_sheet(sheet: &mut Value, id: &str, import: &mut FactImport) -> Result<(), String> {
    let fields = sheet
        .as_object_mut()
        .ok_or("invalid legacy character sheet")?;
    let mut facts = Vec::new();
    let mut extra = Vec::new();
    if let Some(personal) = fields.remove("personal_facts") {
        for value in personal.as_array().ok_or("invalid legacy personal facts")? {
            facts.extend(import.import(value, Some(id), false)?);
        }
    }
    if let Some(name) = fields
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !token(s))
    {
        let display = display_label(name);
        let display = if display.trim().is_empty() {
            "Character"
        } else {
            &display
        };
        extra.push(generated("legacy.name", name));
        fields.insert("name".into(), json!(display));
    }
    if let Some(skills) = fields.get_mut("skills").and_then(Value::as_object_mut) {
        let mut names = BTreeSet::new();
        for (original, rating) in std::mem::take(skills) {
            let base = display_label(&original);
            let mut label = base.clone();
            let mut suffix = 1;
            while label.trim().is_empty()
                || label.trim().to_lowercase().chars().count() > 180
                || !names.insert(label.trim().to_lowercase())
            {
                suffix += 1;
                label = format!(
                    "{} ({suffix})",
                    base.to_lowercase()
                        .chars()
                        .take(150)
                        .collect::<String>()
                        .trim()
                );
            }
            if label != original {
                extra.push(generated(
                    "legacy.skill",
                    &json!({"skill":original,"rating":rating,"imported_as":label}).to_string(),
                ));
            }
            skills.insert(label, rating);
        }
    }
    for (i, stunt) in fields
        .remove("stunts")
        .unwrap_or(Value::Null)
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if let Some(name) = stunt.as_str().or_else(|| stunt["name"].as_str()) {
            let mut text = name.to_owned();
            if let Some(condition) = stunt["condition"].as_str().filter(|s| !s.is_empty()) {
                text.push_str(". ");
                text.push_str(condition);
            }
            extra.push(generated(&format!("legacy.stunt.{i}"), &text));
        }
    }
    for (i, aspect) in fields
        .remove("aspects")
        .unwrap_or(Value::Null)
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if let Some(label) = aspect.as_str().or_else(|| aspect["name"].as_str()) {
            let mut row = generated(&format!("aspect.{i}"), label);
            if let Some(readers) = aspect.get("readers") {
                row["readers"] = readers.clone();
            }
            extra.push(row);
        }
    }
    if let Some(items) = fields.get_mut("techniques").and_then(Value::as_array_mut) {
        let mut names = BTreeSet::new();
        for original in std::mem::take(items) {
            let item = select(&original, &["name", "school", "effect", "aliases"]);
            let labels: Vec<_> = item["name"]
                .as_str()
                .into_iter()
                .chain(
                    item["aliases"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str),
                )
                .map(|s| s.trim().to_lowercase())
                .collect();
            if !labels.iter().any(|label| names.contains(label))
                && validate_sheet(&json!({"name":"Draft","techniques":[item]})).is_ok()
            {
                names.extend(labels);
                items.push(item);
            } else {
                extra.push(generated("legacy.technique", &original.to_string()));
            }
        }
    }
    for row in extra {
        facts.extend(import.import(&row, Some(id), true)?);
    }
    if !facts.is_empty() {
        fields.insert("facts".into(), Value::Array(facts));
    }
    for key in [
        "refresh",
        "points",
        "physical",
        "mental",
        "consequences",
        "minor",
        "stress_limit",
        "pending_income",
        "banked_skills",
        "hp",
        "ac",
        "abilities",
        "saving_throws",
        "class_role",
        "level",
        "spells",
        "spell_slots",
        "spell_slots_max",
        "concentration",
        "features",
        "speed",
        "senses",
        "languages",
        "passive_perception",
        "mana",
        "specialties",
    ] {
        fields.remove(key);
    }
    if fields.contains_key("ruleset_id") {
        fields.insert("ruleset_id".into(), json!("narrative_v1"));
    }
    Ok(())
}

pub fn convert_story(seed: &mut Value) -> Result<(), String> {
    let mut import = FactImport::new(seed);
    let fields = seed.as_object_mut().ok_or("invalid legacy story")?;
    let native = fields.remove("fate").unwrap_or(Value::Null);
    let hero = fields
        .remove("player_character")
        .or_else(|| fields.remove("player"))
        .or_else(|| {
            native
                .get("player_character")
                .or_else(|| native.get("player"))
                .cloned()
        });
    let mut cards = match fields.remove("npcs") {
        None => Vec::new(),
        Some(Value::Array(rows)) => rows,
        Some(Value::Object(map)) => map
            .into_iter()
            .map(|(id, mut row)| {
                row.as_object_mut()
                    .ok_or("invalid legacy NPC card")?
                    .insert("id".into(), json!(id));
                Ok::<_, String>(row)
            })
            .collect::<Result<_, _>>()?,
        _ => return Err("invalid legacy NPC roster".into()),
    };
    let mut sheets = native["npcs"].as_object().cloned().unwrap_or_default();
    for card in &mut cards {
        let id = card["id"]
            .as_str()
            .ok_or("legacy NPC is missing its ID")?
            .to_owned();
        if let Some(Value::Object(overlay)) = sheets.remove(&id) {
            for (key, value) in overlay {
                if key != "id" && key != "name" {
                    card[key] = value;
                }
            }
        }
    }
    for (id, mut card) in sheets {
        card.as_object_mut()
            .ok_or("invalid legacy NPC card")?
            .insert("id".into(), json!(id));
        cards.push(card);
    }
    for card in &cards {
        import.register_npc(card["id"].as_str().ok_or("invalid legacy NPC ID")?, true);
    }
    let mut hero = hero.filter(|pc| !pc.is_null());
    for item in native["techniques"].as_array().into_iter().flatten() {
        let id = item["actor"].as_str().unwrap_or("player");
        let card = if id == "player" {
            hero.as_mut()
        } else {
            cards.iter_mut().find(|c| c["id"] == id)
        };
        if let Some(card) = card {
            append_technique(card, item)?;
        }
    }
    if let Some(mut pc) = hero {
        import_sheet(&mut pc, "player", &mut import)?;
        fields.insert("player_character".into(), pc);
    }
    for card in &mut cards {
        let id = card["id"].as_str().unwrap().to_owned();
        import_sheet(card, &id, &mut import)?;
        card["id"] = json!(import.scope(&id));
    }
    if !cards.is_empty() {
        fields.insert("npcs".into(), Value::Array(cards));
    }
    if let Some(scene) = fields.get_mut("scene") {
        for id in scene
            .get_mut("present_npcs")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(raw) = id.as_str() {
                *id = json!(import.scope(raw));
            }
        }
        if let Some(presence) = scene.get_mut("npc_presence").and_then(Value::as_object_mut) {
            for (id, row) in std::mem::take(presence) {
                presence.insert(import.scope(&id), row);
            }
        }
    }
    if let Some(values) = native["facts"].as_array() {
        let mut facts = Vec::new();
        for value in values {
            let mut row = value.clone();
            if row["subject"] == "scene" {
                if let Some(place) = fields
                    .get("scene")
                    .and_then(|scene| scene["location_id"].as_str())
                    .filter(|s| !s.is_empty())
                {
                    row["subject"] = json!(place);
                }
            }
            facts.extend(import.import(&row, None, false)?);
        }
        fields.insert("narrative".into(), json!({"facts":facts}));
    }
    fields.insert("ruleset_id".into(), json!("narrative_v1"));
    Ok(())
}

impl NarrativeState {
    pub fn from_fate_snapshot(old: &Value) -> Result<Self, String> {
        if old["version"] != 1 {
            return Err("unsupported legacy snapshot version".into());
        }
        let mut import = FactImport::new(old);
        let old_actors = old["actors"]
            .as_object()
            .ok_or("missing legacy character roster")?;
        let mut actors = Map::new();
        for (id, actor) in old_actors {
            if id != "player" {
                import.register_npc(id, false);
            }
            actors.insert(id.clone(), select(actor, &["name", "skills", "stunts"]));
        }
        for item in old["techniques"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
        {
            for id in item["students"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some(card) = actors.get_mut(id) {
                    append_technique(card, item)?;
                }
            }
        }
        let old_facts = old["facts"].as_object().ok_or("missing legacy facts")?;
        let mut facts = Vec::new();
        for row in old_facts.values().filter(|f| f["until"].is_null()) {
            facts.extend(import.import(row, None, false)?);
        }
        let mut player = actors.remove("player").ok_or("missing legacy player")?;
        import_sheet(&mut player, "player", &mut import)?;
        let mut npcs = Map::new();
        for (id, mut card) in actors {
            import_sheet(&mut card, &id, &mut import)?;
            npcs.insert(import.scope(&id), card);
        }
        for (i, aspect) in old["aspects"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .enumerate()
        {
            if aspect["active"] == true {
                let mut readers = aspect["readers"].clone();
                if readers.as_array().is_some_and(Vec::is_empty) && aspect["kind"] != "situational"
                {
                    readers = json!([aspect["owner"]]);
                }
                let row = json!({"subject":aspect["owner"],"key":format!("legacy.aspect.{i}"),"text":aspect["label"],"readers":readers});
                facts.extend(import.import(&row, None, true)?);
            }
        }
        for (i, note) in old["observations"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(source) = note["fact_id"].as_str().and_then(|id| old_facts.get(id)) {
                let row = json!({"subject":source["subject"],"key":format!("legacy.observation.{i}"),"text":note["text"],"readers":[note["who"]]});
                facts.extend(import.import(&row, None, true)?);
            }
        }
        Self::from_seed(&json!({"player_character":player,"npcs":npcs,"narrative":{"facts":facts}}))
    }
}
