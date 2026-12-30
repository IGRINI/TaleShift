use super::Scene;
use crate::Session;
use gml_llm::DeltaSink;
use serde_json::{json, Map, Value};
use std::time::Instant;

pub type Observer = tokio::sync::mpsc::UnboundedSender<(Value, Value)>;

pub(super) fn record(session: &Session, build: impl FnOnce() -> (Value, Value)) {
    if let Some(log) = &session.romance_debug {
        let _ = log.send(build());
    }
}

pub(super) struct Request {
    log: Option<Observer>,
    started: Instant,
}

impl Request {
    pub(super) fn begin(
        session: &Session,
        scene: &Scene,
        reason: &str,
        messages: &Value,
        context: &Value,
    ) -> Self {
        record(session, || {
            let model = session.romance_client.as_ref().map(|client| client.model());
            let instructions = messages
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| m["role"] == "system")
                .filter_map(|m| m["content"].as_str())
                .collect::<Vec<_>>()
                .join("\n\n");
            (
                json!({"kind":reason, "model":model, "participants":scene.cast.iter().map(|p| &p.name).collect::<Vec<_>>()}),
                json!({"instructions":instructions,"context":context}),
            )
        });
        Self {
            log: session.romance_debug.clone(),
            started: Instant::now(),
        }
    }

    pub(super) fn response(&self, data: &Map<String, Value>, usage: &Value) {
        let Some(log) = &self.log else { return };
        let mut output = Map::new();
        for key in [
            "state",
            "beats",
            "recap",
            "rapport",
            "outcomes",
            "interaction",
            "identities",
            "outfits",
            "looks",
            "light_sources",
            "camera",
            "shot",
            "narration",
            "public_action",
        ] {
            if let Some(value) = data.get(key) {
                output.insert(key.to_owned(), value.clone());
            }
        }
        let _ = log.send((json!({
            "input_tokens":usage["in"], "output_tokens":usage["out"],
            "cached_tokens":usage["cached"], "model_ms":self.started.elapsed().as_millis() as u64
        }), json!({"output":output})));
    }
}

impl DeltaSink for Request {
    fn emit(&mut self, _channel: &str, _delta: &str) {}

    fn reset_attempt(&mut self) -> bool {
        true
    }

    fn json_request<'a>(
        &mut self,
        model: &str,
        instructions: &str,
        input: &mut dyn Iterator<Item = &'a str>,
        effort: Option<&str>,
    ) {
        if let Some(log) = &self.log {
            let context = input
                .next()
                .map(|text| serde_json::from_str::<Value>(text).unwrap_or_else(|_| json!(text)));
            let _ = log.send((json!({"model":model,"effort":effort}), json!({
                "instructions":instructions, "context":context, "extra_input":input.collect::<Vec<_>>()
            })));
        }
    }
}
