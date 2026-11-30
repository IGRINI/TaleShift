use serde_json::{Map, Value};

const PROFILE: &[&str] = &[
    "name",
    "pronouns",
    "background",
    "age",
    "physical_type",
    "distinctive_features",
    "current_appearance",
    "life_status",
    "life_status_note",
    "condition",
    "personality",
    "values",
];
const LISTS: &[&str] = &[
    "aspects",
    "stunts",
    "techniques",
    "personal_facts",
    "inventory",
    "equipment",
];

fn visible(row: &Map<String, Value>) -> bool {
    let allowed = |s: &str| matches!(s, "public" | "player" | "actor:player" | "self");
    ["readers", "known_by"].iter().all(|k| {
        row.get(*k).is_none_or(|v| {
            v.as_array()
                .is_some_and(|ids| ids.iter().any(|id| id.as_str().is_some_and(allowed)))
        })
    }) && ["visibility", "scope"]
        .iter()
        .all(|k| row.get(*k).is_none_or(|v| v.as_str().is_some_and(allowed)))
        && row.get("private").is_none_or(|flag| flag == false)
}

fn public_row(field: &str, value: &Value) -> Option<Value> {
    if let Some(text) = value.as_str() {
        return matches!(field, "aspects" | "stunts" | "inventory" | "equipment")
            .then(|| Value::from(text));
    }
    let row = value.as_object()?;
    if !visible(row) {
        return None;
    }
    let keys: &[&str] = match field {
        "aspects" => &["name", "label", "kind"],
        "personal_facts" => &["key", "text", "aspect"],
        "stunts" => &[
            "name",
            "action",
            "skill",
            "condition",
            "bonus",
            "zone_attack",
        ],
        "techniques" => &[
            "id",
            "name",
            "school",
            "action",
            "skill",
            "effect",
            "permission",
            "targets",
            "conditions",
            "aliases",
        ],
        _ => return None,
    };
    let mut out = Map::new();
    for key in keys {
        let Some(v) = row.get(*key) else { continue };
        if *key == "aliases" {
            if let Some(items) = v.as_array() {
                out.insert(
                    (*key).into(),
                    Value::Array(items.iter().filter(|s| s.is_string()).cloned().collect()),
                );
            }
        } else if v.is_string()
            || (*key == "bonus" && v.is_i64())
            || (*key == "zone_attack" && v.is_boolean())
        {
            out.insert((*key).into(), v.clone());
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

pub(super) fn for_agent(sheet: &Value) -> Value {
    let mut out = Map::new();
    for key in PROFILE {
        if let Some(value) = sheet.get(*key).filter(|v| v.is_string()) {
            out.insert((*key).into(), value.clone());
        }
    }
    if let Some(refresh) = sheet.get("refresh").filter(|v| v.is_i64()) {
        out.insert("refresh".into(), refresh.clone());
    }
    if let Some(skills) = sheet.get("skills").and_then(Value::as_object) {
        out.insert(
            "skills".into(),
            Value::Object(
                skills
                    .iter()
                    .filter(|(_, v)| v.is_i64())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            ),
        );
    }
    for key in LISTS {
        if let Some(rows) = sheet.get(*key).and_then(Value::as_array) {
            out.insert(
                (*key).into(),
                Value::Array(rows.iter().filter_map(|row| public_row(key, row)).collect()),
            );
        }
    }
    Value::Object(out)
}

fn identity<'a>(field: &str, row: &'a Value) -> Option<&'a str> {
    if let Some(s) = row.as_str() {
        return Some(s);
    }
    let keys: &[&str] = match field {
        "personal_facts" => &["key"],
        "techniques" => &["id", "name"],
        _ => &["name", "label"],
    };
    keys.iter()
        .find_map(|k| row.get(*k).and_then(Value::as_str))
}

fn merge_public_rows(field: &str, stored: &[Value], edited: &[Value]) -> Vec<Value> {
    let available: Vec<_> = stored
        .iter()
        .filter_map(|row| public_row(field, row).map(|p| (row, p)))
        .collect();
    let mut matches = vec![None; edited.len()];
    let mut used = vec![false; available.len()];
    for (n, item) in edited.iter().enumerate() {
        if let Some(key) = identity(field, item) {
            if let Some((i, _)) = available
                .iter()
                .enumerate()
                .find(|(i, (_, p))| !used[*i] && identity(field, p) == Some(key))
            {
                matches[n] = Some(i);
                used[i] = true;
            }
        }
    }
    if field == "aspects" {
        for (index, row) in edited.iter().enumerate().filter(|(_, r)| {
            matches!(
                r["kind"].as_str(),
                Some("concept" | "trouble" | "relationship")
            )
        }) {
            if matches[index].is_some() {
                continue;
            }
            if let Some((old, _)) = available
                .iter()
                .enumerate()
                .find(|(i, (_, p))| !used[*i] && p["kind"] == row["kind"])
            {
                matches[index] = Some(old);
                used[old] = true;
            }
        }
    }
    if available.len() == edited.len() {
        let mut old = used
            .iter()
            .enumerate()
            .filter_map(|(i, u)| (!u).then_some(i));
        for entry in matches.iter_mut().filter(|m| m.is_none()) {
            *entry = old.next();
        }
    }
    let mut result: Vec<_> = edited
        .iter()
        .zip(matches)
        .map(|(row, matched)| {
            let Some(i) = matched else { return row.clone() };
            let (original, public) = &available[i];
            if *public == *row {
                return (*original).clone();
            }
            if let Some(base) = original.as_object() {
                let mut merged = base.clone();
                if let Some(patch) = row.as_object() {
                    merged.extend(patch.clone())
                } else if row.is_string() {
                    merged.insert("name".into(), row.clone());
                }
                return Value::Object(merged);
            }
            row.clone()
        })
        .collect();
    for (pos, row) in stored
        .iter()
        .enumerate()
        .filter(|(_, row)| public_row(field, row).is_none())
    {
        result.insert(pos.min(result.len()), row.clone());
    }
    result
}

pub(super) fn apply_agent(stored: &Value, shown: &Value, edited: &Value) -> Result<Value, String> {
    let mut sheet = stored.as_object().cloned().unwrap_or_default();
    let edited = for_agent(edited);
    let current = for_agent(stored);
    if let Some(fields) = edited.as_object() {
        for (key, value) in fields {
            if shown.get(key) == Some(value) || current.get(key) == Some(value) {
                continue;
            }
            if shown.get(key) != current.get(key) {
                return Err(format!("Character field {key} changed during this turn. Reload the current sheet before editing it."));
            }
            let before = sheet.get(key);
            let result = if let (Some(original), Some(items)) =
                (before.and_then(Value::as_array), value.as_array())
            {
                Value::Array(merge_public_rows(key, original, items))
            } else if let (Some(original), Some(patch)) =
                (before.and_then(Value::as_object), value.as_object())
            {
                let mut merged = original.clone();
                merge_ratings(&mut merged, patch);
                Value::Object(merged)
            } else {
                value.clone()
            };
            sheet.insert(key.clone(), result);
        }
    }
    Ok(Value::Object(sheet))
}

fn merge_ratings(stored: &mut Map<String, Value>, patch: &Map<String, Value>) {
    for (skill, value) in patch {
        let name = stored
            .keys()
            .find(|key| key.eq_ignore_ascii_case(skill))
            .cloned()
            .unwrap_or_else(|| skill.clone());
        stored.retain(|key, _| key == &name || !key.eq_ignore_ascii_case(skill));
        stored.insert(name, value.clone());
    }
}

pub(super) fn apply_manual(stored: &Value, patch: &Value) -> Value {
    let mut sheet = stored.as_object().cloned().unwrap_or_default();
    if let Some(fields) = patch.as_object() {
        for (key, value) in fields {
            if matches!(
                key.as_str(),
                "aspects" | "stunts" | "techniques" | "personal_facts"
            ) {
                if let (Some(base), Some(incoming)) =
                    (sheet.get(key).and_then(Value::as_array), value.as_array())
                {
                    if base == incoming {
                        continue;
                    }
                    let visible_edits: Vec<_> = incoming
                        .iter()
                        .filter(|row| public_row(key, row).is_some())
                        .cloned()
                        .collect();
                    let mut merged = merge_public_rows(key, base, &visible_edits);
                    for (pos, private) in incoming
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| public_row(key, r).is_none())
                    {
                        if let Some(i) = merged.iter().position(|row| {
                            public_row(key, row).is_none()
                                && (row == private
                                    || identity(key, private)
                                        .is_some_and(|id| identity(key, row) == Some(id)))
                        }) {
                            merged[i] = private.clone();
                        } else {
                            merged.insert(pos.min(merged.len()), private.clone());
                        }
                    }
                    sheet.insert(key.clone(), Value::Array(merged));
                    continue;
                }
            }
            if key == "skills" {
                if let (Some(existing), Some(incoming)) = (
                    sheet.get_mut(key).and_then(Value::as_object_mut),
                    value.as_object(),
                ) {
                    if incoming.is_empty() {
                        existing.clear();
                    } else {
                        merge_ratings(existing, incoming);
                    }
                    continue;
                }
            }
            sheet.insert(key.clone(), value.clone());
        }
    }
    Value::Object(sheet)
}
