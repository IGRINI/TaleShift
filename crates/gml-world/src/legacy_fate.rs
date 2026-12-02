use crate::narrative::NarrativeState;
use serde_json::{json, Map, Value};

fn select(source: &Value, fields: &[&str]) -> Value {
    Value::Object(
        fields
            .iter()
            .filter_map(|&key| source.get(key).map(|v| (key.to_owned(), v.clone())))
            .collect(),
    )
}

fn fact(source: &Value) -> Value {
    select(
        source,
        &["subject", "key", "text", "readers", "recovery", "portable"],
    )
}

fn technique(source: &Value) -> Value {
    select(source, &["name", "school", "effect", "aliases"])
}

fn stunt_facts(actor: &Value, id: &str) -> Vec<Value> {
    actor["stunts"].as_array().into_iter().flatten().enumerate().filter_map(|(i, stunt)| {
        let name = stunt.as_str().or_else(|| stunt["name"].as_str())?;
        let text = match stunt["condition"].as_str().filter(|s| !s.is_empty()) {
            Some(condition) => format!("{name}. {condition}"),
            None => name.to_owned(),
        };
        Some(json!({"subject":id,"key":format!("legacy.stunt.{i}"),"text":text,"readers":[id],"portable":true}))
    }).collect()
}

pub fn convert_sheet(sheet: &mut Value, id: &str) -> Result<(), String> {
    let stunts = stunt_facts(sheet, id);
    let fields = sheet
        .as_object_mut()
        .ok_or("invalid legacy character sheet")?;
    let mut facts: Vec<_> = fields
        .remove("personal_facts")
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(fact)
        .collect();
    facts.extend(stunts);
    if let Some(aspects) = fields.remove("aspects") {
        for (i, aspect) in aspects.as_array().into_iter().flatten().enumerate() {
            if let Some(label) = aspect.as_str().or_else(|| aspect["name"].as_str()) {
                let readers = aspect
                    .get("readers")
                    .cloned()
                    .unwrap_or_else(|| json!([id]));
                facts.push(json!({"key":format!("aspect.{i}"),"text":label,"readers":readers}));
            }
        }
    }
    if !facts.is_empty() {
        fields.insert("facts".into(), json!(facts));
    }
    if let Some(items) = fields.get_mut("techniques").and_then(Value::as_array_mut) {
        for item in items {
            *item = technique(item);
        }
    }
    for key in [
        "stunts",
        "refresh",
        "points",
        "physical",
        "mental",
        "consequences",
        "minor",
        "stress_limit",
        "pending_income",
        "banked_skills",
    ] {
        fields.remove(key);
    }
    if fields.contains_key("ruleset_id") {
        fields.insert("ruleset_id".into(), json!("narrative_v1"));
    }
    Ok(())
}

pub fn convert_story(seed: &mut Value) -> Result<(), String> {
    let fields = seed.as_object_mut().ok_or("invalid legacy story")?;
    let native = fields.remove("fate").unwrap_or(Value::Null);
    let mut hero = fields
        .remove("player_character")
        .or_else(|| fields.remove("player"))
        .or_else(|| {
            native
                .get("player_character")
                .or_else(|| native.get("player"))
                .cloned()
        });
    if let Some(pc) = hero.as_mut().filter(|v| !v.is_null()) {
        convert_sheet(pc, "player")?;
        fields.insert("player_character".into(), pc.take());
    }
    let mut sheets = native["npcs"].as_object().cloned().unwrap_or_default();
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
        convert_sheet(card, &id)?;
    }
    for (id, mut card) in sheets {
        convert_sheet(&mut card, &id)?;
        card["id"] = json!(id);
        cards.push(card);
    }
    for item in native["techniques"].as_array().into_iter().flatten() {
        let id = item["actor"].as_str().unwrap_or("player");
        let card = if id == "player" {
            fields.get_mut("player_character")
        } else {
            cards.iter_mut().find(|c| c["id"] == id)
        };
        if let Some(card) = card.and_then(Value::as_object_mut) {
            let items = card.entry("techniques").or_insert_with(|| json!([]));
            items
                .as_array_mut()
                .ok_or("invalid legacy techniques")?
                .push(technique(item));
        }
    }
    if !cards.is_empty() {
        fields.insert("npcs".into(), json!(cards));
    }
    if let Some(facts) = native["facts"].as_array() {
        fields.insert(
            "narrative".into(),
            json!({"facts":facts.iter().map(fact).collect::<Vec<_>>()}),
        );
    }
    fields.insert("ruleset_id".into(), json!("narrative_v1"));
    Ok(())
}

impl NarrativeState {
    pub fn from_fate_snapshot(old: &Value) -> Result<Self, String> {
        if old["version"] != 1 {
            return Err("unsupported legacy snapshot version".into());
        }
        let old_actors = old["actors"]
            .as_object()
            .ok_or("missing legacy character roster")?;
        let mut actors = Map::new();
        for (id, actor) in old_actors {
            actors.insert(id.clone(), select(actor, &["name", "skills"]));
        }
        for t in old["techniques"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
        {
            for id in t["students"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some(card) = actors.get_mut(id).and_then(Value::as_object_mut) {
                    card.entry("techniques")
                        .or_insert_with(|| json!([]))
                        .as_array_mut()
                        .unwrap()
                        .push(technique(t));
                }
            }
        }
        let player = actors.remove("player").ok_or("missing legacy player")?;
        let old_facts = old["facts"].as_object().ok_or("missing legacy facts")?;
        let mut facts: Vec<_> = old_facts
            .values()
            .filter(|f| f["until"].is_null())
            .map(fact)
            .collect();
        for (id, actor) in old_actors {
            facts.extend(stunt_facts(actor, id));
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
                facts.push(
                    json!({"subject":aspect["owner"],"key":format!("legacy.aspect.{i}"),
                    "text":aspect["label"],"readers":readers}),
                );
            }
        }
        for (i, observation) in old["observations"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(source) = observation["fact_id"]
                .as_str()
                .and_then(|id| old_facts.get(id))
            {
                facts.push(
                    json!({"subject":source["subject"],"key":format!("legacy.observation.{i}"),
                    "text":observation["text"],"readers":[observation["who"]]}),
                );
            }
        }
        Self::from_seed(
            &json!({"player_character":player,"npcs":actors,"narrative":{"facts":facts}}),
        )
    }
}
