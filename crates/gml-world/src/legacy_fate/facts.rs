use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const TEXT_LIMIT: usize = 2400;

pub(super) fn token(value: &str) -> bool {
    !value.trim().is_empty() && value.chars().count() <= 180 && !value.chars().any(char::is_control)
}

pub(super) struct FactImport {
    reserved: BTreeSet<String>,
    used: BTreeSet<(String, String)>,
    seq: u64,
    actor_ids: BTreeMap<String, String>,
}

impl FactImport {
    pub fn new(source: &Value) -> Self {
        fn reserve(value: &Value, out: &mut BTreeSet<String>) {
            if let Some(key) = value.get("key").and_then(Value::as_str) {
                out.insert(key.to_owned());
            }
            match value {
                Value::Array(rows) => rows.iter().for_each(|v| reserve(v, out)),
                Value::Object(map) => {
                    for (key, value) in map {
                        if key.starts_with("legacy_id_") {
                            out.insert(key.clone());
                        }
                        reserve(value, out);
                    }
                }
                Value::String(s) if s.starts_with("legacy_id_") => {
                    out.insert(s.clone());
                }
                _ => {}
            }
        }
        let mut reserved = BTreeSet::new();
        if let Some(fields) = source.as_object() {
            for (key, value) in fields {
                if !matches!(key.as_str(), "receipts" | "events" | "pending" | "conflict") {
                    reserve(value, &mut reserved);
                }
            }
        }
        Self {
            reserved,
            used: BTreeSet::new(),
            seq: 0,
            actor_ids: BTreeMap::new(),
        }
    }

    fn alias(&self, raw: &str) -> String {
        let stem = format!("legacy_id_{:x}", Sha256::digest(raw.as_bytes()));
        if !self.reserved.contains(&stem) {
            return stem;
        }
        (1u64..)
            .map(|i| format!("{stem}_{i}"))
            .find(|name| !self.reserved.contains(name))
            .unwrap()
    }

    fn identifier(&self, value: &str) -> String {
        if token(value) && !value.contains('/') {
            value.to_owned()
        } else {
            self.alias(value)
        }
    }

    pub fn register_npc(&mut self, id: &str, package: bool) {
        let converted = if id == "world" || (package && crate::helpers::safe_id(id, "") != id) {
            self.alias(id)
        } else {
            self.identifier(id)
        };
        self.actor_ids.insert(id.into(), converted);
    }

    pub fn scope(&self, id: &str) -> String {
        self.actor_ids
            .get(id)
            .cloned()
            .unwrap_or_else(|| self.identifier(id))
    }

    fn key(&mut self, subject: &str, preferred: String, generated: bool) -> String {
        if (!generated || !self.reserved.contains(&preferred))
            && self.used.insert((subject.into(), preferred.clone()))
        {
            return preferred;
        }
        loop {
            self.seq += 1;
            let prefix: String = preferred.chars().take(140).collect();
            let candidate = format!("{prefix}.import.{}", self.seq);
            if !self.reserved.contains(&candidate)
                && self.used.insert((subject.into(), candidate.clone()))
            {
                return candidate;
            }
        }
    }

    fn append(
        &mut self,
        rows: &mut Vec<Value>,
        base: &Value,
        preferred: String,
        text: &str,
        generated: bool,
    ) {
        let subject = base["subject"].as_str().unwrap();
        let mut part = 0;
        let mut group = String::new();
        let mut rest = text;
        while !rest.is_empty() {
            let end = if rest.len() <= TEXT_LIMIT && !rest.trim().is_empty() {
                rest.len()
            } else {
                rest.floor_char_boundary((TEXT_LIMIT - 2).min(rest.len()))
            };
            let (chunk, tail) = rest.split_at(end);
            let mut fact = base.clone();
            let preferred_key = if part == 0 {
                preferred.clone()
            } else {
                format!("{group}.part.{part:04}")
            };
            let key = self.key(subject, preferred_key, generated || part > 0);
            if part == 0 {
                group = key.chars().take(150).collect();
            }
            fact["key"] = json!(key);
            fact["text"] = if chunk.trim().is_empty() {
                json!(format!("[{chunk}]"))
            } else {
                json!(chunk)
            };
            rows.push(fact);
            part += 1;
            rest = tail;
        }
    }

    pub fn import(
        &mut self,
        source: &Value,
        owner: Option<&str>,
        generated: bool,
    ) -> Result<Vec<Value>, String> {
        let raw_subject = owner
            .or_else(|| source["subject"].as_str())
            .ok_or("missing legacy fact subject")?;
        let raw_key = source["key"].as_str().ok_or("missing legacy fact key")?;
        let text = source["text"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("missing legacy fact text")?;
        let subject = self.scope(raw_subject);
        let readers: Vec<String> = match source.get("readers") {
            None => owner.into_iter().map(|id| self.scope(id)).collect(),
            Some(r) => r
                .as_array()
                .ok_or("invalid legacy fact audience")?
                .iter()
                .map(|value| {
                    let id = value.as_str().ok_or("invalid legacy reader")?;
                    let id = if let Some(owner) = owner {
                        let id = id
                            .trim()
                            .strip_prefix("actor:")
                            .or_else(|| id.trim().strip_prefix("npc:"))
                            .unwrap_or(id.trim());
                        if id == "self" {
                            owner
                        } else {
                            id
                        }
                    } else {
                        id
                    };
                    Ok::<_, String>(self.scope(id))
                })
                .collect::<Result<_, _>>()?,
        };
        let mut base = json!({"subject":subject,"readers":readers});
        if let Some(portable) = source.get("portable") {
            base["portable"] = portable.clone();
        }
        let mut rows = Vec::new();
        let recovery = source["recovery"].as_str().unwrap_or("");
        if !recovery.is_empty() {
            let trimmed = recovery.trim();
            base["recovery"] =
                json!(&trimmed[..trimmed.floor_char_boundary(TEXT_LIMIT.min(trimmed.len()))]);
        }
        let key = self.identifier(raw_key);
        self.append(&mut rows, &base, key.clone(), text, generated);
        if key != raw_key || subject != raw_subject {
            let label = json!({"subject":raw_subject,"key":raw_key}).to_string();
            self.append(&mut rows, &base, "legacy.source".into(), &label, true);
        }
        if recovery.len() > TEXT_LIMIT {
            self.append(&mut rows, &base, "legacy.recovery".into(), recovery, true);
        }
        Ok(rows)
    }
}
