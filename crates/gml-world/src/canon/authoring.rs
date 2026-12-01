use crate::WorldLore;
use serde_json::{json, Map, Value};

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn normalize_world_draft(draft: &mut Value) -> Result<(), String> {
    let root = draft
        .as_object_mut()
        .ok_or("world draft must be an object")?;
    let alias = root.remove("worldLore");
    let old = root.remove("world_lore").or(alias);
    let mut lore = match old {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map,
        _ => return Err("world_lore must be an object".into()),
    };
    for (field, nested, alias) in [
        ("title", "name", "name"),
        ("genre", "genre", "genre"),
        ("tone", "tone", "tone"),
        ("public_premise", "public_premise", "publicPremise"),
        ("world_size", "scale", "worldSize"),
        ("population", "population", "population"),
    ] {
        let value = text(root, field)
            .or_else(|| text(root, alias))
            .or_else(|| text(&lore, nested))
            .or_else(|| text(&lore, field))
            .map(str::to_owned);
        if let Some(value) = value {
            root.insert(field.into(), json!(value));
            lore.insert(nested.into(), json!(value));
            if field == "world_size" {
                lore.insert("world_size".into(), json!(value));
            }
        }
    }
    if !lore.is_empty() {
        let wrapped = Value::Object(lore);
        serde_json::from_value::<WorldLore>(wrapped.clone())
            .map_err(|e| format!("Invalid world_lore: {e}"))?;
        root.insert("world_lore".into(), wrapped);
    }
    Ok(())
}

pub fn validate_world_handoff(draft: &Value) -> Result<(), String> {
    let Some(root) = draft.as_object() else {
        return Err("world must be an object".into());
    };
    if text(root, "title").is_none() {
        return Err("Give the world a title before using it in a story.".into());
    }
    let raw = root.get("world_lore").cloned().unwrap_or_else(|| json!({}));
    let lore =
        serde_json::from_value::<WorldLore>(raw).map_err(|e| format!("Invalid world_lore: {e}"))?;
    let typed = serde_json::to_value(lore).map_err(|e| e.to_string())?;
    let has_detail = typed.as_object().is_some_and(|fields| {
        fields.iter().any(|(key, value)| {
            if matches!(key.as_str(), "public_premise" | "hidden_premise") {
                return value.as_str().is_some_and(|s| !s.trim().is_empty());
            }
            value.as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
            })
        })
    });
    if !has_detail {
        return Err("Add a premise or at least one concrete detail to the world lore before using it in a story.".into());
    }
    Ok(())
}
