use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::BTreeMap;

pub const CONDITIONS: &str = "CURRENT NARRATIVE CONDITIONS ";

fn indexed(rows: &[Value]) -> Option<BTreeMap<(&str, &str), &Value>> {
    let mut index = BTreeMap::new();
    for row in rows {
        let id = (row["subject"].as_str()?, row["key"].as_str()?);
        if index.insert(id, row).is_some() {
            return None;
        }
    }
    Some(index)
}

pub(crate) fn fact_changes(old: &[Value], current: &[Value]) -> Option<Value> {
    condition_changes(old, current, false)
}

fn condition_changes(old: &[Value], current: &[Value], moved: bool) -> Option<Value> {
    let previous = indexed(old)?;
    let next = indexed(current)?;
    let changed = next
        .iter()
        .filter_map(|(id, row)| {
            (moved && id.0 != "player" || previous.get(id) != Some(row)).then_some(row)
        })
        .collect::<Vec<_>>();
    let removed = previous
        .keys()
        .filter(|id| !next.contains_key(*id))
        .map(|(subject, key)| json!({"subject":subject,"key":key}))
        .collect::<Vec<_>>();
    Some(json!({"added_or_changed":changed,"no_longer_in_view":removed}))
}

pub fn gm_history_projection(history: &[Value]) -> impl Iterator<Item = Cow<'_, Value>> {
    let mut previous: Option<Value> = None;
    history.iter().map(move |message| {
        let Some(raw) = message["content"]
            .as_str()
            .filter(|_| message["role"] == "user")
            .and_then(|s| s.strip_prefix(CONDITIONS))
        else {
            return Cow::Borrowed(message);
        };
        let current = serde_json::from_str::<Value>(raw).ok().filter(|v| {
            v.as_object().is_some_and(|obj| obj.len() == 2)
                && v["facts"].is_array()
                && v["place"].is_string()
        });
        let old = std::mem::replace(&mut previous, current);
        let (Some(old), Some(new)) = (old, previous.as_ref()) else {
            return Cow::Borrowed(message);
        };
        let moved = old["place"] != new["place"];
        let Some(changes) = condition_changes(
            old["facts"].as_array().unwrap(),
            new["facts"].as_array().unwrap(),
            moved,
        ) else {
            return Cow::Borrowed(message);
        };
        let text = if moved {
            format!(
                "NARRATIVE CONDITION CHANGES (now at {}. Full scene and player changes. Unchanged player facts still apply) {changes}",
                new["place"]
            )
        } else {
            format!("NARRATIVE CONDITION CHANGES (same place; unchanged facts still apply) {changes}")
        };
        if text.len() >= raw.len() {
            return Cow::Borrowed(message);
        }
        let mut delta = message.clone();
        delta["content"] = Value::String(text);
        Cow::Owned(delta)
    })
}
