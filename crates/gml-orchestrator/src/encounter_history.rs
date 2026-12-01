use crate::Session;
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) fn remove_inline_portraits(session: &mut Session) {
    let images: BTreeMap<_, _> = session
        .world
        .creatures
        .values()
        .filter(|c| !c.template.image.is_empty())
        .map(|c| (&c.template.id, c.template.image.as_str()))
        .collect();
    if images.is_empty() {
        return;
    }
    for msg in session
        .gm_messages
        .iter_mut()
        .chain(session.character_generator_messages.iter_mut())
        .chain(session.location_generator_messages.iter_mut())
        .chain(session.npc_messages.values_mut().flatten())
    {
        remove(msg, &images);
    }
}

fn remove(value: &mut Value, images: &BTreeMap<&String, &str>) {
    match value {
        Value::Array(values) => {
            for row in values {
                remove(row, images)
            }
        }
        Value::Object(map) => {
            for row in map.values_mut() {
                remove(row, images)
            }
        }
        Value::String(s) if s.contains("data:image/") => {
            for uri in images.values() {
                if s.contains(*uri) {
                    *s = s.replace(*uri, "[creature portrait]");
                }
            }
        }
        _ => {}
    }
}
