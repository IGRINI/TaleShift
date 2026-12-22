//! `OpenAICompatClient` — the OpenAI-compatible `/v1/chat/completions` client.
//!
//! Faithful port of `llm_client.OpenAICompatClient`. Works with local llama.cpp
//! and external OpenAI-compatible providers; llama.cpp-only request fields are
//! sent only when `config.USE_LLAMA_TEMPLATE_KWARGS` is enabled.
//!
//! Byte-fidelity focus: [`build_payload`] reproduces the EXACT request body key
//! set, ordering, and conditional gating from Python `_payload`, with numeric
//! types matched (e.g. `min_p` / `top_k` as integers, sampling floats as floats)
//! so the wire bytes — and thus the prompt-cache prefix — match Python. The
//! `preserve_order` serde feature keeps insertion order on serialization.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{Map, Value};

use crate::catalog::model_rows;
use crate::endpoint::Transport;

use gml_config::{Config, RuntimeSettings, SamplingPreset};

use gml_llm::{
    assistant_msg, channel, clean, loads_map, parse_tool_calls, proper_nouns_line, stats, think,
    Backend, BackendError, ChatOutput, ChatStreamOutput, DeltaSink, JsonStreamOutput,
    SessionIdentity,
};

/// The OpenAI-compatible chat client.
///
/// Shares the connector's transport and holds the active model id, a call log, and
/// the shared [`Config`] / [`RuntimeSettings`] used to build request bodies.
pub struct OpenAICompatClient {
    transport: Transport,
    model: Mutex<String>,
    reasoning_effort: Mutex<Option<String>>,
    game_speed: Mutex<gml_llm::GameSpeed>,
    identity: SessionIdentity,
    /// `self.call_log` — appended on every call via `_remember`.
    call_log: Mutex<Vec<Map<String, Value>>>,
    /// `self._last_stream_elapsed_ms` — set after each stream completes.
    last_stream_elapsed_ms: Mutex<Option<f64>>,
    cfg: Arc<Config>,
    settings: Arc<RuntimeSettings>,
}

impl OpenAICompatClient {
    pub async fn new(cfg: Arc<Config>, settings: Arc<RuntimeSettings>) -> Self {
        let transport = Transport::from_discovery(&cfg).await;
        let model = transport.snapshot().default_model.clone();
        Self::with_transport(cfg, settings, transport, model)
    }

    pub fn with_model(
        cfg: Arc<Config>,
        settings: Arc<RuntimeSettings>,
        model: impl Into<String>,
    ) -> Self {
        let transport = Transport::from_config(&cfg);
        Self::with_transport(cfg, settings, transport, model.into())
    }

    pub(crate) fn with_transport(
        cfg: Arc<Config>,
        settings: Arc<RuntimeSettings>,
        transport: Transport,
        model: String,
    ) -> Self {
        Self {
            transport,
            reasoning_effort: Mutex::default(),
            game_speed: Mutex::default(),
            model: Mutex::new(model),
            identity: SessionIdentity::new(),
            call_log: Mutex::new(Vec::new()),
            last_stream_elapsed_ms: Mutex::new(None),
            cfg,
            settings,
        }
    }

    /// A snapshot of the call log (`self.call_log`).
    pub fn call_log(&self) -> Vec<Map<String, Value>> {
        self.call_log.lock().expect("call_log lock").clone()
    }

    pub(crate) async fn advertised_models(&self) -> Vec<Value> {
        let endpoint = self.transport.snapshot();
        let response = self
            .transport
            .models_request(&endpoint)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status);
        match response {
            Ok(response) => response
                .json::<Value>()
                .await
                .map(|catalog| {
                    let rows = model_rows(&catalog);
                    endpoint.remember_models(&rows);
                    rows
                })
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    /// `_payload(...)` — build the request body. Public for testing the exact
    /// key set / order / gating. See [`build_payload`].
    pub fn payload(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think_flag: Option<bool>,
        json_mode: bool,
        stream: bool,
        reasoning_role: &str,
    ) -> Value {
        let model = self.model_for_role(reasoning_role);
        let override_effort = self
            .reasoning_effort
            .lock()
            .expect("reasoning effort lock")
            .clone();
        let (levels, speeds) = self
            .transport
            .snapshot()
            .capabilities(&model, self.cfg.use_llama_template_kwargs);
        let explicit = override_effort.is_some();
        let effort = override_effort
            .unwrap_or_else(|| self.settings.role_settings(reasoning_role, None).effort);
        let template = self.cfg.use_llama_template_kwargs && levels.is_none();
        let selected = match levels {
            Some(levels) if levels.contains(&effort) => effort.as_str(),
            None if template && matches!(effort.as_str(), "none" | "low") => effort.as_str(),
            None if !template && explicit => effort.as_str(),
            _ => "default",
        };
        let mut payload = build_payload_with_effort(
            &self.cfg,
            &self.settings,
            &model,
            messages,
            tools,
            think_flag,
            json_mode,
            stream,
            reasoning_role,
            Some(selected),
            template,
        );
        let speed = *self.game_speed.lock().expect("game speed lock");
        if let Some(tier) = speed.service_tier(reasoning_role, &speeds) {
            payload["service_tier"] = Value::from(tier);
        }
        if !self.cfg.prompt_cache_key.trim().is_empty() {
            payload
                .as_object_mut()
                .expect("OpenAI-compatible payload is always an object")
                .insert(
                    "prompt_cache_key".to_string(),
                    Value::String(
                        self.identity
                            .prompt_cache_key(self.cfg.prompt_cache_key.trim()),
                    ),
                );
        }
        payload
    }

    fn model_for_role(&self, reasoning_role: &str) -> String {
        if reasoning_role == gml_config::Role::Compact.as_str() {
            let compact_model = self.cfg.compact_model.trim();
            if !compact_model.is_empty() {
                return compact_model.to_string();
            }
        }
        self.model.lock().expect("model lock").clone()
    }

    /// `_remember(label, usage, timings, elapsed_ms)` — normalize stats, append a
    /// call-log row, return the stats.
    ///
    /// Python:
    /// ```python
    /// def _remember(self, label, usage, timings, elapsed_ms=None):
    ///     if not timings and elapsed_ms is not None:
    ///         timings = {"prompt_ms": 0, "predicted_ms": elapsed_ms}
    ///     stats = _stats(usage, timings)
    ///     row = {"label": label, **stats,
    ///            "tokens": stats.get("prompt_eval_count", 0) + stats.get("eval_count", 0)}
    ///     self.call_log.append(row)
    ///     return stats
    /// ```
    fn remember(
        &self,
        label: &str,
        usage: Option<&Value>,
        timings: Option<&Value>,
        elapsed_ms: Option<f64>,
    ) -> Map<String, Value> {
        let synth;
        let timings_ref = if !is_truthy_opt(timings) {
            if let Some(ms) = elapsed_ms {
                synth = serde_json::json!({"prompt_ms": 0, "predicted_ms": ms});
                Some(&synth)
            } else {
                timings
            }
        } else {
            timings
        };
        let st = stats(usage, timings_ref);

        // row = {"label": label, **stats, "tokens": ...}
        let mut row = Map::new();
        row.insert("label".to_string(), Value::String(label.to_string()));
        for (k, v) in &st {
            row.insert(k.clone(), v.clone());
        }
        let prompt = st
            .get("prompt_eval_count")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let eval = st.get("eval_count").and_then(|v| v.as_i64()).unwrap_or(0);
        row.insert("tokens".to_string(), Value::from(prompt + eval));
        self.call_log.lock().expect("call_log lock").push(row);
        st
    }

    /// `_post(payload)` — POST and parse JSON, attaching `_client_elapsed_ms`.
    async fn post(&self, payload: &Value) -> Result<Value, BackendError> {
        let t0 = Instant::now();
        let resp = self
            .transport
            .request(reqwest::Method::POST, "chat/completions")
            .json(payload)
            .send()
            .await
            .map_err(BackendError::new)?;
        let resp = resp.error_for_status().map_err(BackendError::new)?;
        let mut data: Value = resp.json().await.map_err(BackendError::new)?;
        let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
        if let Value::Object(ref mut m) = data {
            m.insert("_client_elapsed_ms".to_string(), Value::from(elapsed));
        }
        Ok(data)
    }

    /// `_stream(payload)` — POST with streaming, parse SSE `data:` lines, invoke
    /// `on_chunk` for each parsed JSON chunk. Sets `last_stream_elapsed_ms` at
    /// the end.
    ///
    /// Python:
    /// ```python
    /// with self._http.stream("POST", url, json=payload) as r:
    ///     r.raise_for_status()
    ///     for line in r.iter_lines():
    ///         if not line or not line.startswith("data:"):
    ///             continue
    ///         chunk = line[5:].strip()
    ///         if chunk == "[DONE]":
    ///             break
    ///         try:
    ///             yield json.loads(chunk)
    ///         except Exception:
    ///             continue
    /// self._last_stream_elapsed_ms = (time.perf_counter() - t0) * 1000
    /// ```
    async fn stream<F: FnMut(Value)>(
        &self,
        payload: &Value,
        mut on_chunk: F,
    ) -> Result<(), BackendError> {
        use futures_util::StreamExt;

        let t0 = Instant::now();
        let resp = self
            .transport
            .request(reqwest::Method::POST, "chat/completions")
            .json(payload)
            .send()
            .await
            .map_err(BackendError::new)?;
        let resp = resp.error_for_status().map_err(BackendError::new)?;

        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();

        while let Some(item) = stream.next().await {
            let bytes = item.map_err(BackendError::new)?;
            buf.extend_from_slice(&bytes);
            // iter_lines() splits on line boundaries. Process complete lines.
            loop {
                let Some(pos) = buf.iter().position(|&b| b == b'\n') else {
                    break;
                };
                let mut line: Vec<u8> = buf.drain(..=pos).collect();
                // drop trailing \n and optional \r
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                process_sse_line(&line, &mut on_chunk);
            }
        }
        // Process any trailing partial line without a newline (httpx iter_lines
        // would also yield a final line at EOF).
        if !buf.is_empty() {
            process_sse_line(&buf, &mut on_chunk);
        }

        *self.last_stream_elapsed_ms.lock().expect("elapsed lock") =
            Some(t0.elapsed().as_secs_f64() * 1000.0);
        Ok(())
    }
}

/// Decide whether an SSE line is a `data:` chunk and forward the parsed JSON.
/// Returns `true` if `[DONE]` was seen (caller may stop, though we keep reading
/// to drain — matching the practical effect of Python's `break`).
fn process_sse_line<F: FnMut(Value)>(line: &[u8], on_chunk: &mut F) {
    let Ok(text) = std::str::from_utf8(line) else {
        return;
    };
    // `if not line or not line.startswith("data:"): continue`
    if text.is_empty() || !text.starts_with("data:") {
        return;
    }
    // chunk = line[5:].strip()
    let chunk = text[5..].trim_matches(|c: char| c.is_whitespace());
    if chunk == "[DONE]" {
        return;
    }
    if let Ok(v) = serde_json::from_str::<Value>(chunk) {
        on_chunk(v);
    }
    // else: continue (skip malformed chunk)
}

/// `_payload(...)` — free function so it can be unit-tested without a live
/// client. Reproduces the Python body byte-for-byte (key set, order, gating,
/// numeric types).
#[allow(clippy::too_many_arguments)]
pub fn build_payload(
    cfg: &Config,
    settings: &RuntimeSettings,
    model: &str,
    messages: &Value,
    tools: Option<&Value>,
    think_flag: Option<bool>,
    json_mode: bool,
    stream: bool,
    reasoning_role: &str,
) -> Value {
    build_payload_with_effort(
        cfg,
        settings,
        model,
        messages,
        tools,
        think_flag,
        json_mode,
        stream,
        reasoning_role,
        None,
        cfg.use_llama_template_kwargs,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_payload_with_effort(
    cfg: &Config,
    settings: &RuntimeSettings,
    model: &str,
    messages: &Value,
    tools: Option<&Value>,
    think_flag: Option<bool>,
    json_mode: bool,
    stream: bool,
    reasoning_role: &str,
    effort: Option<&str>,
    template: bool,
) -> Value {
    let mut p = Map::new();
    // p = {"model": ..., "messages": ..., "stream": ...}
    p.insert("model".to_string(), Value::String(model.to_string()));
    p.insert("messages".to_string(), messages.clone());
    p.insert("stream".to_string(), Value::Bool(stream));

    // if config.PROMPT_CACHE_KEY: p["prompt_cache_key"] = ...
    if !cfg.prompt_cache_key.is_empty() {
        p.insert(
            "prompt_cache_key".to_string(),
            Value::String(cfg.prompt_cache_key.clone()),
        );
    }
    // if config.PROMPT_CACHE_RETENTION: p["prompt_cache_retention"] = ...
    if !cfg.prompt_cache_retention.is_empty() {
        p.insert(
            "prompt_cache_retention".to_string(),
            Value::String(cfg.prompt_cache_retention.clone()),
        );
    }

    // max_output_tokens = runtime_settings.max_output_tokens()
    let max_output_tokens = settings.max_output_tokens();
    if max_output_tokens > 0 {
        p.insert("max_tokens".to_string(), Value::from(max_output_tokens));
    }

    // if tools: ...
    let tools_truthy = matches!(tools, Some(Value::Array(a)) if !a.is_empty())
        || matches!(tools, Some(v) if is_truthy(v) && !v.is_array())
        || matches!(tools, Some(Value::Object(o)) if !o.is_empty());
    if tools_truthy {
        if let Some(t) = tools {
            p.insert("tools".to_string(), t.clone());
        }
        let tool_choice = settings.tool_choice_for_request(true);
        p.insert(
            "tool_choice".to_string(),
            Value::String(tool_choice.clone()),
        );
        // parallel_tool_calls = parallel_tool_calls_for_request(True) and tool_choice != "none"
        let parallel = settings.parallel_tool_calls_for_request(true) && tool_choice != "none";
        p.insert("parallel_tool_calls".to_string(), Value::Bool(parallel));
    }

    if json_mode {
        p.insert(
            "response_format".to_string(),
            serde_json::json!({"type": "json_object"}),
        );
    }

    // if think is not None: ...
    if let Some(think_val) = think_flag {
        // effective_think = runtime_settings.reasoning_enabled(think, reasoning_role)
        let effective_think = think_val
            && match effort {
                Some(level) => !matches!(level, "none" | "default"),
                None => settings.role_reasoning_enabled(reasoning_role),
            };
        let sampling: SamplingPreset = if effective_think {
            gml_config::SAMPLING_THINK
        } else {
            gml_config::SAMPLING_PLAIN
        };
        if template {
            // p["chat_template_kwargs"] = {"enable_thinking": bool(effective_think)}
            let mut ctk = Map::new();
            ctk.insert("enable_thinking".to_string(), Value::Bool(effective_think));
            if effort != Some("default") || !think_val {
                p.insert("chat_template_kwargs".to_string(), Value::Object(ctk));
            }
            // p.update(sampling) — insert sampling fields in dict order:
            // temperature, top_p, top_k, min_p, presence_penalty (with exact types)
            insert_sampling(&mut p, &sampling);
            // if config.LLAMA_CACHE_REUSE > 0: p["n_cache_reuse"] = LLAMA_CACHE_REUSE
            if cfg.llama_cache_reuse > 0 {
                p.insert(
                    "n_cache_reuse".to_string(),
                    Value::from(cfg.llama_cache_reuse),
                );
            }
        } else {
            if let Some(level) = effort {
                if level != "default" && think_val {
                    p.insert("reasoning_effort".into(), Value::from(level));
                }
            } else if reasoning_role == gml_config::Role::ImagePrompt.as_str() {
                if let Some(reasoning) = settings.reasoning_for_request(think_flag, reasoning_role)
                {
                    p.insert("reasoning_effort".into(), reasoning["effort"].clone());
                }
            }
            // Keep only widely-supported fields: temperature, top_p, presence_penalty
            for key in ["temperature", "top_p", "presence_penalty"] {
                if let Some(v) = sampling_field(&sampling, key) {
                    p.insert(key.to_string(), v);
                }
            }
        }
    }

    // if stream: p["stream_options"] = {"include_usage": True}
    if stream {
        let mut so = Map::new();
        so.insert("include_usage".to_string(), Value::Bool(true));
        p.insert("stream_options".to_string(), Value::Object(so));
    }

    Value::Object(p)
}

/// Insert the sampling preset fields in Python dict order with exact JSON number
/// types. `min_p` and `top_k` are integers in the Python dicts; the rest are
/// floats. Reproducing the numeric type matters for wire byte-identity.
fn insert_sampling(p: &mut Map<String, Value>, s: &SamplingPreset) {
    p.insert("temperature".to_string(), float_value(s.temperature));
    p.insert("top_p".to_string(), float_value(s.top_p));
    p.insert("top_k".to_string(), Value::from(s.top_k));
    p.insert("min_p".to_string(), min_p_value(s.min_p));
    p.insert(
        "presence_penalty".to_string(),
        float_value(s.presence_penalty),
    );
}

/// One sampling field by key, with exact numeric type (used for the
/// non-llama subset path).
fn sampling_field(s: &SamplingPreset, key: &str) -> Option<Value> {
    match key {
        "temperature" => Some(float_value(s.temperature)),
        "top_p" => Some(float_value(s.top_p)),
        "presence_penalty" => Some(float_value(s.presence_penalty)),
        _ => None,
    }
}

/// Serialize a float the way Python `json.dumps` would for these preset values
/// (e.g. `0.6`, `0.95`, `0.8`, `1.5`). serde_json's f64 formatting matches.
fn float_value(x: f64) -> Value {
    Value::from(x)
}

/// `min_p` is the Python int `0`. SamplingPreset stores it as f64 `0.0`; emit it
/// as an integer to match the Python wire bytes (`0`, not `0.0`).
fn min_p_value(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < (i64::MAX as f64) {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn is_truthy_opt(v: Option<&Value>) -> bool {
    v.map(is_truthy).unwrap_or(false)
}

#[async_trait]
impl Backend for OpenAICompatClient {
    fn connector_id(&self) -> &str {
        "openai-compatible"
    }

    fn model(&self) -> String {
        self.model.lock().expect("model lock").clone()
    }

    fn set_game_speed(&self, speed: gml_llm::GameSpeed) {
        *self.game_speed.lock().expect("game speed lock") = speed;
    }

    fn set_reasoning_effort(&self, effort: &str) {
        *self.reasoning_effort.lock().expect("reasoning effort lock") = Some(effort.to_owned());
    }

    fn set_model(&self, model: &str) {
        let m = model.trim();
        if m.is_empty() {
            return;
        }
        let changed = {
            let mut current = self.model.lock().expect("model lock");
            if *current == m {
                false
            } else {
                *current = m.to_string();
                true
            }
        };
        if changed {
            self.identity.reset_cache_scope();
        }
    }

    fn set_session_identity(&self, session_id: Option<&str>, thread_id: Option<&str>) {
        self.identity.set(session_id, thread_id);
    }

    fn session_id(&self) -> String {
        self.identity.session_id()
    }

    fn thread_id(&self) -> String {
        self.identity.thread_id()
    }

    fn prompt_cache_key(&self) -> String {
        if self.cfg.prompt_cache_key.trim().is_empty() {
            String::new()
        } else {
            self.identity
                .prompt_cache_key(self.cfg.prompt_cache_key.trim())
        }
    }

    async fn list_models(&self) -> Vec<Value> {
        let models = self.advertised_models().await;
        if models.is_empty() {
            let m = self.model.lock().expect("model lock").clone();
            vec![serde_json::json!({"id": m, "name": m, "supported": true})]
        } else {
            models
        }
    }

    async fn chat(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think_flag: Option<bool>,
        reasoning_role: &str,
    ) -> Result<ChatOutput, BackendError> {
        let payload = self.payload(messages, tools, think_flag, false, false, reasoning_role);
        let data = self.post(&payload).await?;
        self.remember(
            "chat",
            data.get("usage"),
            data.get("timings"),
            data.get("_client_elapsed_ms").and_then(|v| v.as_f64()),
        );
        let msg = data
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .cloned()
            .ok_or_else(|| BackendError::new("missing choices[0].message"))?;
        let raw = msg.get("tool_calls");
        let content = msg.get("content").and_then(|v| v.as_str()).unwrap_or("");
        Ok(ChatOutput {
            thinking: think(msg.get("reasoning_content").and_then(|v| v.as_str())),
            content: clean(content),
            calls: parse_tool_calls(raw),
            assistant_msg: assistant_msg(content, raw),
        })
    }

    async fn chat_json(
        &self,
        messages: &Value,
        think_flag: Option<bool>,
        reasoning_role: &str,
    ) -> Result<Map<String, Value>, BackendError> {
        // First attempt: JSON object mode, think as given. The expected shape is
        // prompt-described; schemas are deliberately not sent to the model.
        let payload = self.payload(messages, None, think_flag, true, false, reasoning_role);
        let data = self.post(&payload).await?;
        self.remember(
            "chat_json",
            data.get("usage"),
            data.get("timings"),
            data.get("_client_elapsed_ms").and_then(|v| v.as_f64()),
        );
        let content = data
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let out = loads_map(content);
        if !out.is_empty() {
            return Ok(out);
        }
        // Fallback: same json_object mode, think=False.
        let payload2 = self.payload(messages, None, Some(false), true, false, reasoning_role);
        let data2 = self.post(&payload2).await?;
        self.remember(
            "chat_json_fallback",
            data2.get("usage"),
            data2.get("timings"),
            data2.get("_client_elapsed_ms").and_then(|v| v.as_f64()),
        );
        let content2 = data2
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(|v| v.as_str())
            .unwrap_or("{}");
        Ok(loads_map(content2))
    }

    async fn summarize(&self, text: &str, proper_nouns: &[String]) -> Result<String, BackendError> {
        let sys = gml_prompts::render_gm_compact_system(&proper_nouns_line(proper_nouns));
        // text[:config.COMPACT_INPUT_CHARS] — clip by CHARS (Unicode scalars).
        let clipped: String = text
            .chars()
            .take(self.cfg.compact_input_chars.max(0) as usize)
            .collect();
        let messages = serde_json::json!([
            {"role": "system", "content": sys},
            {"role": "user", "content": clipped},
        ]);
        let out = self
            .chat(
                &messages,
                None,
                Some(true),
                gml_config::Role::Compact.as_str(),
            )
            .await?;
        Ok(out
            .content
            .trim_matches(|c: char| c.is_whitespace())
            .to_string())
    }

    async fn chat_stream(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think_flag: Option<bool>,
        reasoning_role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<ChatStreamOutput, BackendError> {
        let payload = self.payload(messages, tools, think_flag, false, true, reasoning_role);

        let mut t_parts: Vec<String> = Vec::new();
        let mut c_parts: Vec<String> = Vec::new();
        // tool_acc: index -> {id, name, args}
        let mut tool_acc: std::collections::BTreeMap<i64, ToolAcc> =
            std::collections::BTreeMap::new();
        let mut usage: Option<Value> = None;
        let mut timings: Option<Value> = None;

        self.stream(&payload, |obj| {
            if let Some(u) = obj.get("usage").filter(|v| is_truthy(v)) {
                usage = Some(u.clone());
            }
            if let Some(t) = obj.get("timings").filter(|v| is_truthy(v)) {
                timings = Some(t.clone());
            }
            let ch = obj.get("choices").and_then(|c| c.get(0));
            let Some(ch) = ch else {
                return;
            };
            let delta = ch.get("delta");
            let Some(delta) = delta else {
                return;
            };
            if let Some(t) = delta.get("reasoning_content").and_then(|v| v.as_str()) {
                if !t.is_empty() {
                    t_parts.push(t.to_string());
                    sink.emit(channel::THINKING, t);
                }
            }
            if let Some(c) = delta.get("content").and_then(|v| v.as_str()) {
                if !c.is_empty() {
                    c_parts.push(c.to_string());
                    sink.emit(channel::CONTENT, c);
                }
            }
            if let Some(Value::Array(tcs)) = delta.get("tool_calls") {
                for tc in tcs {
                    let idx = tc.get("index").and_then(|v| v.as_i64()).unwrap_or(0);
                    let acc = tool_acc.entry(idx).or_default();
                    if let Some(id) = tc.get("id").and_then(|v| v.as_str()) {
                        if !id.is_empty() {
                            acc.id = id.to_string();
                        }
                    }
                    if let Some(func) = tc.get("function") {
                        if let Some(name) = func.get("name").and_then(|v| v.as_str()) {
                            if !name.is_empty() {
                                acc.name = name.to_string();
                            }
                        }
                        if let Some(args) = func.get("arguments").and_then(|v| v.as_str()) {
                            if !args.is_empty() {
                                acc.args.push_str(args);
                            }
                        }
                    }
                }
            }
        })
        .await?;

        // raw = [{id, type:"function", function:{name, arguments}} for ... if name]
        let raw: Vec<Value> = tool_acc
            .values()
            .filter(|a| !a.name.is_empty())
            .map(|a| {
                serde_json::json!({
                    "id": a.id,
                    "type": "function",
                    "function": {"name": a.name, "arguments": a.args},
                })
            })
            .collect();
        let raw_val = Value::Array(raw);

        let stats = self.remember(
            "chat_stream",
            usage.as_ref(),
            timings.as_ref(),
            *self.last_stream_elapsed_ms.lock().expect("elapsed lock"),
        );

        let content_joined: String = c_parts.concat();
        let thinking_joined: String = t_parts.concat();
        Ok(ChatStreamOutput {
            thinking: think(Some(&thinking_joined)),
            content: clean(&content_joined),
            calls: parse_tool_calls(Some(&raw_val)),
            assistant_msg: assistant_msg(&content_joined, Some(&raw_val)),
            stats,
        })
    }

    async fn chat_json_stream(
        &self,
        messages: &Value,
        think_flag: Option<bool>,
        reasoning_role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<JsonStreamOutput, BackendError> {
        let payload = self.payload(messages, None, think_flag, true, true, reasoning_role);

        let mut parts: Vec<String> = Vec::new();
        let mut usage: Option<Value> = None;
        let mut timings: Option<Value> = None;

        self.stream(&payload, |obj| {
            if let Some(u) = obj.get("usage").filter(|v| is_truthy(v)) {
                usage = Some(u.clone());
            }
            if let Some(t) = obj.get("timings").filter(|v| is_truthy(v)) {
                timings = Some(t.clone());
            }
            let ch = obj.get("choices").and_then(|c| c.get(0));
            if let Some(ch) = ch {
                if let Some(c) = ch
                    .get("delta")
                    .and_then(|d| d.get("content"))
                    .and_then(|v| v.as_str())
                {
                    if !c.is_empty() {
                        parts.push(c.to_string());
                        sink.emit(channel::CONTENT, c);
                    }
                }
            }
        })
        .await?;

        let joined: String = parts.concat();
        let mut data = loads_map(&joined);
        let stats = self.remember(
            "chat_json_stream",
            usage.as_ref(),
            timings.as_ref(),
            *self.last_stream_elapsed_ms.lock().expect("elapsed lock"),
        );
        // If streaming produced no object, retry once through the non-streaming
        // JSON-object path.
        if data.is_empty() {
            // Python fallback passes think defaulted (True) — chat_json default
            // think=True; only reasoning_role is overridden.
            data = self.chat_json(messages, Some(true), reasoning_role).await?;
        }
        Ok(JsonStreamOutput { data, stats })
    }
}

/// Accumulator for a streamed tool call (Python `tool_acc[index]`).
#[derive(Default)]
struct ToolAcc {
    id: String,
    name: String,
    args: String,
}
