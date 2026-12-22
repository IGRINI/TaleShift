use serde_json::Value;

use crate::npc::{is_npc_card_message, strip_npc_memory_recap};

const SITUATION: &str = "CURRENT SITUATION (what's happening now, what you react to):";
const SCENE: &str = "YOUR CURRENT SCENE SLICE (what is actually around you):\n";
const LIMITS: &str = "VISIBLE SCENE LIMITS (physical facts you must obey):\n";

#[derive(Default)]
struct Previous {
    scene: String,
    facts: Option<Vec<Value>>,
    limits: String,
}

impl Previous {
    fn scene(&mut self, value: &str) -> String {
        let (body, facts) = value
            .split_once("\nNarrative: ")
            .map_or((value, None), |(body, facts)| (body, Some(facts)));
        let body = body
            .split_once("\nEntity refs for visible text:\n")
            .map_or(body, |(s, _)| s);
        let mut lines = Vec::new();
        if self.scene != body {
            body.clone_into(&mut self.scene);
            lines.push(body.to_owned());
        }
        if let Some(raw) = facts {
            let rows = serde_json::from_str::<Value>(raw)
                .ok()
                .filter(|v| v.as_object().is_some_and(|o| o.len() == 1))
                .and_then(|mut data| data.get_mut("known_facts").map(Value::take));
            if let Some(Value::Array(rows)) = rows {
                if self.facts.as_ref() != Some(&rows) {
                    let delta = self
                        .facts
                        .as_ref()
                        .and_then(|old| crate::scene_history::fact_changes(old, &rows))
                        .map(|v| format!("Known fact changes: {v}"))
                        .filter(|text| text.len() < raw.len());
                    lines.push(delta.unwrap_or_else(|| format!("Narrative: {raw}")));
                    self.facts = Some(rows);
                }
            } else {
                self.facts = None;
                lines.push(format!("Narrative: {raw}"));
            }
        }
        lines.join("\n")
    }

    fn exchange(&mut self, message: &Value) -> Value {
        if is_npc_card_message(message) {
            return message.clone();
        }
        let mut out = message.clone();
        if message["role"] == "assistant" {
            let Some(mut data) = message["content"]
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
            else {
                return out;
            };
            if let Some(fields) = data.as_object_mut() {
                if let Some(response) = fields
                    .get("response")
                    .and_then(Value::as_str)
                    .filter(|r| !r.trim().is_empty())
                    .map(str::to_owned)
                {
                    for key in ["speech", "action"] {
                        if fields
                            .get(key)
                            .and_then(Value::as_str)
                            .is_some_and(|s| response.contains(s))
                        {
                            fields.remove(key);
                        }
                    }
                    if fields
                        .get("beats")
                        .and_then(Value::as_array)
                        .is_some_and(|beats| {
                            beats.iter().all(|beat| {
                                beat["text"].as_str().is_some_and(|s| response.contains(s))
                            })
                        })
                    {
                        fields.remove("beats");
                    }
                    fields.remove("reasoning");
                    out["content"] = Value::String(data.to_string());
                }
            }
            return out;
        }
        if message["role"] != "user"
            || !message["content"]
                .as_str()
                .is_some_and(|s| s.starts_with("NPC PERCEPTION BRIEF RULES:\n"))
        {
            return out;
        }
        strip_npc_memory_recap(&mut out);
        let text = out["content"].as_str().unwrap_or_default();
        let Some((_, body)) = text.split_once(SITUATION) else {
            return out;
        };
        let mut blocks = Vec::new();
        for section in body.split("\n\n") {
            if let Some(scene) = section.strip_prefix(SCENE) {
                let changed = self.scene(scene);
                if !changed.is_empty() {
                    blocks.push(format!("{SCENE}{changed}"));
                }
            } else if let Some(limits) = section.strip_prefix(LIMITS) {
                if limits != self.limits {
                    limits.clone_into(&mut self.limits);
                    blocks.push(section.to_string());
                }
            } else {
                blocks.push(section.to_string());
            }
        }
        out["content"] = Value::String(format!("{SITUATION}{}", blocks.join("\n\n")));
        out
    }
}

pub fn npc_history_projection(history: &[Value]) -> Vec<Value> {
    let mut previous = Previous::default();
    history
        .iter()
        .map(|message| previous.exchange(message))
        .collect()
}
