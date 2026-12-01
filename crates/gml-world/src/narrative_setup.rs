use crate::narrative;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn validate_draft(sheet: &Value) -> Result<(), String> {
    let mut candidate = sheet.clone();
    let fields = candidate
        .as_object_mut()
        .ok_or("character sheet must be an object")?;
    if fields.get("name").is_none_or(|value| value == "") {
        fields.insert("name".into(), json!("Draft"));
    }
    narrative::validate_sheet(&candidate)
}

pub fn validate_story(seed: &Value) -> Result<(), String> {
    if !seed.is_object() || seed.get("fate").is_some() {
        return Err("invalid narrative story".into());
    }
    if let Some(hero) = seed
        .get("player_character")
        .or_else(|| seed.get("player"))
        .filter(|v| !v.is_null())
    {
        narrative::validate_sheet(hero)?;
    }
    let mut ids = BTreeSet::new();
    if let Some(npcs) = seed.get("npcs") {
        for npc in npcs.as_array().ok_or("npcs must be an array")? {
            let id = npc["id"].as_str().ok_or("NPC id required")?;
            if id.is_empty()
                || matches!(id, "player" | "scene" | "world" | "gm" | "public")
                || crate::helpers::safe_id(id, "") != id
                || !ids.insert(id)
            {
                return Err(format!("invalid or duplicate NPC id: {id}"));
            }
            narrative::validate_sheet(npc)?;
        }
    }
    if let Some(creatures) = seed.pointer("/scene/creatures") {
        for creature in creatures
            .as_array()
            .ok_or("scene.creatures must be an array")?
        {
            let id = creature["id"]
                .as_str()
                .ok_or("creature instance id required")?;
            if matches!(id, "player" | "scene" | "world" | "gm" | "public")
                || id.is_empty()
                || !ids.insert(id)
                || creature["template_id"]
                    .as_str()
                    .is_none_or(|s| s.trim().is_empty())
            {
                return Err("a scene creature needs a distinct id and a template_id".into());
            }
        }
    }
    if let Some(native) = seed.get("narrative") {
        if !native.is_object()
            || native.get("player_character").is_some()
            || native.get("npcs").is_some()
        {
            return Err(
                "narrative setup accepts world facts; put actors in the story roster".into(),
            );
        }
        let mut complete = seed.clone();
        if complete
            .get("player_character")
            .or_else(|| complete.get("player"))
            .is_none_or(Value::is_null)
        {
            complete["player_character"] = json!({"name":"Draft"});
        }
        narrative::NarrativeState::from_seed(&complete)?;
    }
    Ok(())
}
