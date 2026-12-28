//! `CodexClient` — the ChatGPT Codex Responses API adapter implementing the
//! [`gml_llm::Backend`] trait.
//!
//! Faithful port of `codex_client.CodexClient`. Translates TaleShift's
//! chat-completions-like interface into the ChatGPT Codex Responses endpoint
//! (`POST {CODEX_BASE_URL}/responses`), normalizes the SSE stream, tool calls,
//! model listing, and token usage back to TaleShift's shapes.
//!
//! HTTP: uses `reqwest` (plain TLS, header-spoofing only — the Codex Responses
//! backend does NOT use JA3 impersonation today; see PORT_PLAN §1.3 / §3.2).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use serde_json::{json, Map, Value};
use tokio::sync::OnceCell;

use gml_config::{Config, Role, RuntimeSettings};
use gml_llm::backend::{
    channel as llm_channel, Backend, BackendError, ChatOutput, ChatStreamOutput, DeltaSink,
    JsonStreamOutput,
};
use gml_llm::retry::{AttemptError, ResponseAttempt};
use gml_llm::SessionIdentity;

use crate::oauth;
use crate::responses::{
    assistant_msg, clean, convert_tool_for_responses, loads, raw_tool_calls,
    split_messages_for_responses, think,
};
use crate::stream::{channel as sse_channel, StreamAccumulator, StreamResult};
use crate::transport::Transport;

mod diagnostics;
mod images;
#[cfg(test)]
mod reasoning_tests;

const RESPONSES_LITE_HEADER: &str = "x-openai-internal-codex-responses-lite";

#[derive(Default)]
pub(crate) struct ModelProtocols {
    entries: RwLock<HashMap<String, ModelProtocol>>,
    pending: Mutex<Weak<ModelLookup>>,
}

struct ModelLookup {
    authorization: Option<HeaderValue>,
    account: Option<HeaderValue>,
    result: OnceCell<Result<Value, BackendError>>,
}

#[derive(Clone, Default)]
struct ModelProtocol {
    lite: Option<bool>,
    efforts: Vec<String>,
    speeds: Vec<gml_llm::GameSpeed>,
    summaries: Option<bool>,
}

impl ModelProtocols {
    fn lookup(&self, headers: &HeaderMap) -> Arc<ModelLookup> {
        let authorization = headers.get(AUTHORIZATION);
        let account = headers.get("chatgpt-account-id");
        let mut pending = self.pending.lock().expect("pending Codex models lock");
        if let Some(lookup) = pending.upgrade() {
            if lookup.authorization.as_ref() == authorization && lookup.account.as_ref() == account
            {
                return lookup;
            }
        }
        let lookup = Arc::new(ModelLookup {
            authorization: authorization.cloned(),
            account: account.cloned(),
            result: OnceCell::new(),
        });
        *pending = Arc::downgrade(&lookup);
        lookup
    }

    pub fn update(&self, rows: &[Value]) {
        let mut protocols = self.entries.write().expect("model protocols lock");
        for protocol in protocols.values_mut() {
            protocol.speeds.clear();
        }
        for row in rows {
            if let Some(id) = row["id"].as_str() {
                protocols.insert(
                    id.to_owned(),
                    ModelProtocol {
                        lite: row["use_responses_lite"].as_bool(),
                        efforts: gml_config::supported_reasoning_efforts(row.as_object()),
                        speeds: gml_llm::GameSpeed::advertised(row),
                        summaries: row["supports_reasoning_summaries"].as_bool(),
                    },
                );
            }
        }
    }

    fn get(&self, model: &str) -> Option<ModelProtocol> {
        self.entries
            .read()
            .expect("model protocols lock")
            .get(model)
            .cloned()
    }
}

/// The Codex Responses API client.
pub struct CodexClient {
    protocols: Arc<ModelProtocols>,
    compact_discovery: OnceCell<()>,
    responses_url: String,
    models_url: String,
    http: Transport,
    model: Mutex<String>,
    reasoning_effort: Mutex<Option<String>>,
    game_speed: Mutex<gml_llm::GameSpeed>,
    identity: SessionIdentity,
    /// `self._turn_state` — updated from the `x-codex-turn-state` response header.
    turn_state: Mutex<String>,
    /// `self.call_log`.
    call_log: Mutex<Vec<Map<String, Value>>>,
    cfg: Arc<Config>,
    settings: Arc<RuntimeSettings>,
}

impl CodexClient {
    /// Build the client (`CodexClient.__init__`).
    ///
    /// `installation_id` is a *persisted per-install* uuid (PORT_PLAN risk #9:
    /// "prefer a persisted per-install uuid") rather than a fresh per-process
    /// one. See [`crate::install_id::installation_id`].
    pub fn new(cfg: Arc<Config>, settings: Arc<RuntimeSettings>) -> Self {
        let http = Transport::new(&cfg);
        Self::with_shared(cfg, settings, Arc::default(), http)
    }

    pub(crate) fn with_shared(
        cfg: Arc<Config>,
        settings: Arc<RuntimeSettings>,
        protocols: Arc<ModelProtocols>,
        http: Transport,
    ) -> Self {
        let base = cfg.codex_base_url.trim_end_matches('/').to_string();
        let responses_url = format!("{base}/responses");
        let models_url = format!("{base}/models");

        let model = {
            // self._model = config.CODEX_MODEL or config.MODEL

            if !cfg.codex_model.is_empty() {
                cfg.codex_model.clone()
            } else {
                cfg.model.clone()
            }
        };

        // SessionIdentity generates fresh session/thread/installation uuids; we
        // override installation_id with the persisted per-install value.
        let identity = SessionIdentity::new();

        CodexClient {
            protocols,
            compact_discovery: OnceCell::new(),
            responses_url,
            models_url,
            http,
            reasoning_effort: Mutex::default(),
            game_speed: Mutex::default(),
            model: Mutex::new(model),
            identity,
            turn_state: Mutex::new(String::new()),
            call_log: Mutex::new(Vec::new()),
            cfg,
            settings,
        }
    }

    /// `self.session_id`.
    pub fn session_id(&self) -> String {
        self.identity.session_id()
    }

    /// `self.thread_id`.
    pub fn thread_id(&self) -> String {
        self.identity.thread_id()
    }

    /// Snapshot of the call log.
    pub fn call_log(&self) -> Vec<Map<String, Value>> {
        self.call_log.lock().expect("call_log lock").clone()
    }

    /// Effective prompt-cache key. A configured key is a namespace and the
    /// rotating thread id remains the per-history cache scope.
    pub fn prompt_cache_key(&self) -> String {
        self.identity
            .prompt_cache_key(&self.cfg.codex_prompt_cache_key)
    }

    async fn request_payload(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think_flag: Option<bool>,
        json_mode: bool,
        reasoning_role: &str,
    ) -> Value {
        if reasoning_role == Role::Compact.as_str() {
            self.compact_discovery
                .get_or_init(|| async {
                    let model = self.model_for_role(reasoning_role);
                    if self.protocols.get(&model).is_none() {
                        self.list_models().await;
                    }
                })
                .await;
        }
        self.payload(messages, tools, think_flag, json_mode, reasoning_role)
    }

    /// `_payload(messages, tools, think, json_mode, reasoning_role)` — build the
    /// Responses request body. Public for testing the exact shape.
    pub fn payload(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think_flag: Option<bool>,
        json_mode: bool,
        reasoning_role: &str,
    ) -> Value {
        let settings = self.settings.get();
        let model = self.model_for_role(reasoning_role);
        let protocol = self.protocols.get(&model);
        let use_responses_lite = protocol
            .as_ref()
            .and_then(|p| p.lite)
            .unwrap_or_else(|| model_uses_responses_lite(&model));
        let (instructions, mut input_items) = split_messages_for_responses(messages);

        // json_object text.format requires the word "json" somewhere in the INPUT
        // messages (the Responses API does not scan `instructions`, where the
        // system prompt lands). Append a trailing hint message when absent —
        // appending keeps the shared prompt-cache prefix byte-identical.
        if json_mode && !input_items_mention_json(&input_items) {
            let json_hint =
                gml_prompts::render_prompt(gml_prompts::PromptId::JsonObjectInputHint, json!({}))
                    .expect("embedded JSON-object input hint must render");
            input_items.push(json!({
                "type": "message",
                "role": "user",
                "content": [{
                    "type": "input_text",
                    "text": json_hint
                }],
            }));
        }

        // converted_tools = [convert_tool_for_responses(t) for t in (tools or [])]
        let converted_tools: Vec<Value> = match tools {
            Some(Value::Array(a)) => a.iter().map(convert_tool_for_responses).collect(),
            _ => Vec::new(),
        };
        let has_tools = !converted_tools.is_empty();
        let tool_choice = self.settings.tool_choice_for_request(has_tools);

        if use_responses_lite {
            let mut lite_input = Vec::with_capacity(input_items.len() + 2);
            lite_input.push(json!({
                "type": "additional_tools",
                "role": "developer",
                "tools": converted_tools,
            }));
            if !instructions.is_empty() {
                lite_input.push(json!({
                    "type": "message",
                    "role": "developer",
                    "content": [{
                        "type": "input_text",
                        "text": instructions,
                    }],
                }));
            }
            lite_input.append(&mut input_items);
            input_items = lite_input;
        }

        let mut payload = Map::new();
        payload.insert("model".into(), Value::String(model));
        let speed = *self.game_speed.lock().expect("game speed lock");
        if let Some(tier) = protocol
            .as_ref()
            .and_then(|p| speed.service_tier(reasoning_role, &p.speeds))
        {
            payload.insert("service_tier".into(), json!(tier));
        }
        payload.insert("input".into(), Value::Array(input_items));
        if !use_responses_lite {
            payload.insert("instructions".into(), Value::String(instructions));
            payload.insert("tools".into(), Value::Array(converted_tools));
        }
        payload.insert("tool_choice".into(), Value::String(tool_choice.clone()));
        // parallel_tool_calls = parallel_tool_calls_for_request(has_tools) and tool_choice != "none"
        let parallel = !use_responses_lite
            && self.settings.parallel_tool_calls_for_request(has_tools)
            && tool_choice != "none";
        payload.insert("parallel_tool_calls".into(), Value::Bool(parallel));
        payload.insert("store".into(), Value::Bool(false));
        payload.insert("stream".into(), Value::Bool(true));
        payload.insert("include".into(), Value::Array(Vec::new()));
        let mut client_metadata = Map::new();
        client_metadata.insert("application".into(), Value::String("taleshift".into()));
        client_metadata.insert("provider".into(), Value::String("codex-oauth".into()));
        payload.insert("client_metadata".into(), Value::Object(client_metadata));

        // payload["prompt_cache_key"] = config.CODEX_PROMPT_CACHE_KEY or self._thread_id
        payload.insert(
            "prompt_cache_key".into(),
            Value::String(self.prompt_cache_key()),
        );

        // reasoning = runtime_settings.reasoning_for_request(think, reasoning_role)
        // Responses Lite requires all_turns even when effort/summary are disabled.
        let effort = self.reasoning_effort.lock().expect("reasoning effort lock");
        let mut reasoning = match effort.as_deref() {
            None if think_flag == Some(true)
                && protocol
                    .as_ref()
                    .is_some_and(|p| p.efforts.iter().any(|e| e == "none"))
                && self
                    .settings
                    .role_settings(reasoning_role, Some(&settings))
                    .effort
                    == "none" =>
            {
                Map::from_iter([("effort".into(), json!("none"))])
            }
            None => self
                .settings
                .reasoning_for_request(think_flag, reasoning_role)
                .unwrap_or_default(),
            Some("default") => Map::new(),
            Some(level) if think_flag == Some(true) => {
                let mut reasoning = Map::from_iter([("effort".into(), json!(level))]);
                if level != "none" {
                    reasoning.insert("summary".into(), json!("auto"));
                }
                reasoning
            }
            Some(_) => Map::new(),
        };
        if let Some(level) = reasoning.get("effort").and_then(Value::as_str) {
            let supported = match &protocol {
                Some(p) => p.efforts.iter().any(|e| e == level),
                None => reasoning_role != Role::Compact.as_str(),
            };
            if level == "default" || !supported {
                reasoning.clear();
            }
        }
        if protocol
            .as_ref()
            .is_some_and(|p| p.summaries == Some(false))
        {
            reasoning.remove("summary");
        }
        if use_responses_lite {
            reasoning.insert("context".into(), Value::String("all_turns".into()));
        }
        if !reasoning.is_empty() {
            payload.insert("reasoning".into(), Value::Object(reasoning));
            payload.insert(
                "include".into(),
                Value::Array(vec![Value::String("reasoning.encrypted_content".into())]),
            );
        }

        // text: {verbosity?, format?}
        let mut text = Map::new();
        let verbosity = settings
            .get("text_verbosity")
            .and_then(|v| v.as_str())
            .unwrap_or("default");
        if verbosity != "default" {
            text.insert("verbosity".into(), Value::String(verbosity.to_string()));
        }
        if json_mode {
            // The expected shape belongs in the prompt. The provider receives
            // only loose JSON-object mode, never a response schema.
            let mut format = Map::new();
            format.insert("type".into(), Value::String("json_object".into()));
            text.insert("format".into(), Value::Object(format));
        }
        if !text.is_empty() {
            payload.insert("text".into(), Value::Object(text));
        }

        let max_output_tokens = self.settings.max_output_tokens();
        if max_output_tokens > 0 {
            payload.insert("max_output_tokens".into(), Value::from(max_output_tokens));
        }

        Value::Object(payload)
    }

    /// `_auth_headers(accept_sse)` — assemble the request headers, refreshing the
    /// OAuth credential first.
    async fn auth_headers(
        &self,
        accept_sse: bool,
        use_responses_lite: bool,
    ) -> Result<reqwest::header::HeaderMap, BackendError> {
        let credential = oauth::ensure_fresh_credential(&self.http.auth, &self.cfg)
            .await
            .map_err(BackendError::new)?;

        let mut headers = reqwest::header::HeaderMap::new();
        let mut put = |name: &'static str, value: String| {
            if let Ok(v) = reqwest::header::HeaderValue::from_str(&value) {
                // Custom (non-standard) header names need HeaderName::from_static.
                if let Ok(hn) = reqwest::header::HeaderName::from_bytes(name.as_bytes()) {
                    headers.insert(hn, v);
                }
            }
        };
        put(
            "authorization",
            format!("Bearer {}", credential.access_token.trim()),
        );
        put("originator", self.cfg.codex_originator.clone());
        put("user-agent", self.cfg.codex_user_agent.clone());
        put("version", self.cfg.codex_client_version.clone());
        put("session-id", self.identity.session_id());
        put("thread-id", self.identity.thread_id());
        put("x-client-request-id", self.identity.thread_id());
        put(
            "x-codex-installation-id",
            crate::install_id::installation_id(),
        );
        if accept_sse {
            put("accept", "text/event-stream".to_string());
        }
        if use_responses_lite {
            put(RESPONSES_LITE_HEADER, "true".to_string());
        }
        if let Some(account_id) = &credential.account_id {
            put("chatgpt-account-id", account_id.clone());
        }
        let turn_state = self.turn_state.lock().expect("turn_state lock").clone();
        if !turn_state.is_empty() {
            put("x-codex-turn-state", turn_state);
        }
        Ok(headers)
    }

    /// `_remember(label, usage, elapsed_ms)`.
    fn remember(&self, label: &str, usage: Option<&Value>, elapsed_ms: f64) -> Map<String, Value> {
        let stats = usage_stats(usage, Some(elapsed_ms));
        let mut row = Map::new();
        row.insert("label".into(), Value::String(label.to_string()));
        for (k, v) in &stats {
            row.insert(k.clone(), v.clone());
        }
        let prompt = stats
            .get("prompt_eval_count")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let eval = stats
            .get("eval_count")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        row.insert("tokens".into(), Value::from(prompt + eval));
        self.call_log.lock().expect("call_log lock").push(row);
        stats
    }

    async fn collect_stream(
        &self,
        payload: &Value,
        sink: &mut (dyn DeltaSink + Send),
        content_only: bool,
    ) -> Result<(StreamResult, f64), BackendError> {
        let started = Instant::now();
        let lite =
            payload.pointer("/input/0/type").and_then(Value::as_str) == Some("additional_tools");
        let log = diagnostics::RequestLog::new("responses");
        let headers = self
            .auth_headers(true, lite)
            .await
            .inspect_err(|_| log.failure("auth"))?;
        let mut attempt = ResponseAttempt::new("codex", sink);
        loop {
            match self
                .response_once(payload, headers.clone(), &mut attempt, content_only)
                .await
            {
                Ok(result) => return Ok((result, started.elapsed().as_secs_f64() * 1000.0)),
                Err(error) => attempt.retry(error).await?,
            }
            self.check_retry_auth(&headers).await?;
        }
    }

    async fn check_retry_auth(&self, headers: &HeaderMap) -> Result<(), BackendError> {
        let current = self.auth_headers(false, false).await?;
        if current.get(AUTHORIZATION) != headers.get(AUTHORIZATION)
            || current.get("chatgpt-account-id") != headers.get("chatgpt-account-id")
        {
            return Err(BackendError::new(
                "Codex authentication changed during the request",
            ));
        }
        Ok(())
    }

    async fn response_once(
        &self,
        payload: &Value,
        headers: HeaderMap,
        sink: &mut (dyn DeltaSink + Send),
        content_only: bool,
    ) -> Result<StreamResult, AttemptError> {
        const IDLE: Duration = Duration::from_secs(120);
        let log = diagnostics::RequestLog::new("responses");
        let request = self
            .http
            .api
            .post(&self.responses_url)
            .headers(headers)
            .json(payload);
        let mut resp = send_request(request, &log, IDLE).await?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let after = resp.headers().get(reqwest::header::RETRY_AFTER).cloned();
            let body = tokio::time::timeout(Duration::from_secs(5), resp.text())
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            log.http(status, &body);
            return Err(AttemptError::http(
                status,
                after
                    .as_ref()
                    .map(|value| value.to_str().unwrap_or_default()),
                BackendError::new(redacted_provider_error(status, &body)),
            ));
        }

        let mut acc = StreamAccumulator::new();
        let mut buf = Vec::new();
        let mut data_lines = Vec::new();
        'stream: loop {
            let chunk = tokio::time::timeout(IDLE, resp.chunk())
                .await
                .map_err(|_| AttemptError::interrupted("Codex response stream was idle"))?
                .map_err(|error| AttemptError::interrupted(log.transport("stream", error)))?;
            if let Some(bytes) = &chunk {
                buf.extend_from_slice(bytes);
            } else {
                buf.extend_from_slice(b"\n\n");
            }
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let raw: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&raw);
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("data:") {
                    data_lines.push(rest.trim().to_owned());
                } else if line.is_empty() && !data_lines.is_empty() {
                    let text = data_lines.join("\n");
                    data_lines.clear();
                    if text == "[DONE]" {
                        break 'stream;
                    }
                    let event = json_event(&text).inspect_err(|_| log.failure("stream_json"))?;
                    let deltas = acc.handle(&event).map_err(|error| {
                        log.event(&event);
                        AttemptError::event(&event, BackendError::new(error))
                    })?;
                    for (channel, delta) in deltas {
                        match channel {
                            sse_channel::THINKING if !content_only => {
                                sink.emit(llm_channel::THINKING, &delta)
                            }
                            sse_channel::CONTENT => sink.emit(llm_channel::CONTENT, &delta),
                            _ => {}
                        }
                    }
                    if acc.done {
                        break 'stream;
                    }
                }
            }
            if chunk.is_none() {
                log.failure("stream_eof");
                return Err(AttemptError::interrupted(
                    "Codex response stream ended before completion",
                ));
            }
        }

        let completed = acc.done;
        let result = acc.finish();
        if !completed && result.content.is_empty() && result.calls.is_empty() {
            log.failure("stream_empty");
            return Err(AttemptError::interrupted(
                "Codex returned an empty response stream",
            ));
        }
        if let Some(state) = resp
            .headers()
            .get("x-codex-turn-state")
            .and_then(|value| value.to_str().ok())
            .filter(|s| !s.is_empty())
        {
            *self.turn_state.lock().expect("turn_state lock") = state.to_owned();
        }
        Ok(result)
    }
}

async fn send_request(
    request: reqwest::RequestBuilder,
    log: &diagnostics::RequestLog,
    timeout: Duration,
) -> Result<reqwest::Response, AttemptError> {
    let started = Instant::now();
    tokio::time::timeout(timeout, request.send())
        .await
        .map_err(|_| {
            log.failure("headers_timeout");
            AttemptError::interrupted("Codex response headers timed out")
        })?
        .map_err(|error| {
            let retry = crate::transport::retryable_send(&error, started.elapsed());
            let error = log.transport("send", error);
            if retry {
                AttemptError::interrupted(error)
            } else {
                error.into()
            }
        })
}

#[async_trait]
impl Backend for CodexClient {
    fn connector_id(&self) -> &str {
        "codex"
    }

    fn model(&self) -> String {
        self.model.lock().expect("model lock").clone()
    }

    fn model_for_role(&self, reasoning_role: &str) -> String {
        let compact = self.cfg.codex_compact_model.trim();
        if reasoning_role == Role::Compact.as_str() && !compact.is_empty() {
            compact.to_owned()
        } else {
            self.model()
        }
    }

    fn supports_native_tool_search(&self) -> bool {
        model_supports_native_tool_search(&self.model())
    }

    fn set_game_speed(&self, speed: gml_llm::GameSpeed) {
        *self.game_speed.lock().expect("game speed lock") = speed;
    }

    fn set_reasoning_effort(&self, effort: &str) {
        *self.reasoning_effort.lock().expect("reasoning effort lock") = Some(effort.to_owned());
    }

    fn set_model(&self, model: &str) {
        let m = model.trim();
        if !m.is_empty() {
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
                self.turn_state.lock().expect("turn_state lock").clear();
                self.identity.reset_cache_scope();
            }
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
        CodexClient::prompt_cache_key(self)
    }

    async fn list_models(&self) -> Vec<Value> {
        let Ok(rows) = self.list_models_inner().await else {
            return Vec::new();
        };
        self.protocols.update(&rows);
        rows
    }

    async fn chat(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think_flag: Option<bool>,
        reasoning_role: &str,
    ) -> Result<ChatOutput, BackendError> {
        let payload = self
            .request_payload(messages, tools, think_flag, false, reasoning_role)
            .await;
        let mut sink = gml_llm::NullSink;
        let (result, elapsed_ms) = self.collect_stream(&payload, &mut sink, false).await?;
        self.remember("chat", result.usage.as_ref(), elapsed_ms);
        let raw = raw_tool_calls(&result.calls);
        Ok(ChatOutput {
            thinking: think(&result.thinking),
            content: clean(&result.content),
            calls: gml_llm::parse_tool_calls(Some(&Value::Array(raw.clone()))),
            assistant_msg: assistant_msg(&result.content, &raw),
        })
    }

    async fn chat_json(
        &self,
        messages: &Value,
        think_flag: Option<bool>,
        reasoning_role: &str,
    ) -> Result<Map<String, Value>, BackendError> {
        let payload = self
            .request_payload(messages, None, think_flag, true, reasoning_role)
            .await;
        let mut sink = gml_llm::NullSink;
        let (result, elapsed_ms) = self.collect_stream(&payload, &mut sink, false).await?;
        self.remember("chat_json", result.usage.as_ref(), elapsed_ms);
        Ok(loads(&result.content))
    }

    async fn summarize(&self, text: &str, proper_nouns: &[String]) -> Result<String, BackendError> {
        let proper_nouns_line = gml_prompts::gm_compact_connector_proper_nouns_line(proper_nouns);
        let sys = gml_prompts::render_gm_compact_system(&proper_nouns_line);
        // text[:config.COMPACT_INPUT_CHARS] — clip by chars (Unicode scalars).
        let clipped: String = text
            .chars()
            .take(self.cfg.compact_input_chars.max(0) as usize)
            .collect();
        let messages = serde_json::json!([
            {"role": "system", "content": sys},
            {"role": "user", "content": clipped},
        ]);
        let out = self
            .chat(&messages, None, Some(true), Role::Compact.as_str())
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
        let payload = self
            .request_payload(messages, tools, think_flag, false, reasoning_role)
            .await;
        let (result, elapsed_ms) = self.collect_stream(&payload, sink, false).await?;
        let stats = self.remember("chat_stream", result.usage.as_ref(), elapsed_ms);
        let raw = raw_tool_calls(&result.calls);
        Ok(ChatStreamOutput {
            thinking: think(&result.thinking),
            content: clean(&result.content),
            calls: gml_llm::parse_tool_calls(Some(&Value::Array(raw.clone()))),
            assistant_msg: assistant_msg(&result.content, &raw),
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
        let payload = self
            .request_payload(messages, None, think_flag, true, reasoning_role)
            .await;
        let (result, elapsed_ms) = self.collect_stream(&payload, sink, true).await?;
        let stats = self.remember("chat_json_stream", result.usage.as_ref(), elapsed_ms);
        Ok(JsonStreamOutput {
            data: loads(&result.content),
            stats,
        })
    }
}

fn model_supports_native_tool_search(model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    model.contains("gpt-5.4")
        || model.contains("gpt-5.5")
        || model.contains("gpt-5.6")
        || model.starts_with("gpt-6")
}

fn model_uses_responses_lite(model: &str) -> bool {
    model.trim().to_ascii_lowercase().starts_with("gpt-5.6")
}

fn sort_models_for_picker(models: &mut [Value]) {
    models.sort_by(|a, b| {
        let sa = a.get("supported").and_then(Value::as_bool).unwrap_or(false);
        let sb = b.get("supported").and_then(Value::as_bool).unwrap_or(false);

        (!sa)
            .cmp(&(!sb))
            .then_with(|| {
                let pa = a.get("priority").and_then(Value::as_i64).unwrap_or(0);
                let pb = b.get("priority").and_then(Value::as_i64).unwrap_or(0);
                pa.cmp(&pb)
            })
            .then_with(|| {
                let na = a.get("name").and_then(Value::as_str).unwrap_or("");
                let nb = b.get("name").and_then(Value::as_str).unwrap_or("");
                na.cmp(nb)
            })
    });
}

impl CodexClient {
    async fn fetch_models(
        &self,
        headers: HeaderMap,
        log: &diagnostics::RequestLog,
    ) -> Result<Value, BackendError> {
        let mut sink = gml_llm::NullSink;
        let mut attempt = ResponseAttempt::new("codex-models", &mut sink);
        tokio::time::timeout(crate::transport::MODELS_TIMEOUT, async {
            loop {
                match self.models_once(headers.clone()).await {
                    Ok(data) => return Ok(data),
                    Err(error) => attempt.retry(error).await?,
                }
                self.check_retry_auth(&headers).await?;
            }
        })
        .await
        .map_err(|_| {
            log.failure("timeout");
            BackendError::new("Codex model discovery timed out")
        })?
    }

    async fn models_once(&self, headers: HeaderMap) -> Result<Value, AttemptError> {
        let log = diagnostics::RequestLog::new("models");
        let request = self
            .http
            .api
            .get(&self.models_url)
            .headers(headers)
            .query(&[("client_version", &self.cfg.codex_client_version)]);
        let resp = send_request(request, &log, crate::transport::MODELS_TIMEOUT).await?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .map(|value| value.to_str().unwrap_or_default());
            log.http(status, "");
            return Err(AttemptError::http(
                status,
                after,
                BackendError::new(format!("Codex models endpoint failed with status {status}")),
            ));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|error| AttemptError::interrupted(log.transport("stream", error)))?;
        serde_json::from_slice(&bytes).map_err(|error| {
            log.failure("decode");
            if error.is_eof() {
                AttemptError::interrupted(error)
            } else {
                BackendError::new(error).into()
            }
        })
    }

    pub(crate) async fn list_models_inner(&self) -> Result<Vec<Value>, BackendError> {
        let log = diagnostics::RequestLog::new("models");
        let headers = self
            .auth_headers(false, false)
            .await
            .inspect_err(|_| log.failure("auth"))?;
        let lookup = self.protocols.lookup(&headers);
        let data = lookup
            .result
            .get_or_init(|| self.fetch_models(headers, &log))
            .await
            .as_ref()
            .map_err(Clone::clone)?;
        // raw_models = data.get("models") or data.get("data") or []
        let raw_models = data
            .get("models")
            .filter(|v| is_truthy(v))
            .or_else(|| data.get("data").filter(|v| is_truthy(v)));
        let self_model = self.model.lock().expect("model lock").clone();
        let mut models: Vec<Value> = Vec::new();
        if let Some(Value::Array(items)) = raw_models {
            for raw in items {
                let Some(obj) = raw.as_object() else { continue };
                // slug = raw.get("slug") or raw.get("id") or raw.get("model")
                let slug = obj
                    .get("slug")
                    .filter(|v| is_truthy(v))
                    .or_else(|| obj.get("id").filter(|v| is_truthy(v)))
                    .or_else(|| obj.get("model").filter(|v| is_truthy(v)))
                    .and_then(|v| v.as_str());
                let Some(slug) = slug else { continue };
                let visibility = obj
                    .get("visibility")
                    .filter(|v| is_truthy(v))
                    .and_then(|v| v.as_str())
                    .unwrap_or("list")
                    .to_string();
                if visibility != "list" && slug != self_model {
                    continue;
                }
                let name = obj
                    .get("display_name")
                    .filter(|v| is_truthy(v))
                    .and_then(|v| v.as_str())
                    .unwrap_or(slug);
                let supported = obj.get("supported_in_api").map(is_truthy).unwrap_or(true);
                let mut entry = Map::new();
                entry.insert("id".into(), Value::String(slug.to_string()));
                entry.insert("slug".into(), Value::String(slug.to_string()));
                entry.insert("name".into(), Value::String(name.to_string()));
                entry.insert(
                    "description".into(),
                    Value::String(
                        obj.get("description")
                            .filter(|v| is_truthy(v))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    ),
                );
                entry.insert("supported".into(), Value::Bool(supported));
                entry.insert("visibility".into(), Value::String(visibility));
                entry.insert(
                    "priority".into(),
                    obj.get("priority").cloned().unwrap_or(Value::from(0)),
                );
                entry.insert(
                    "context_window".into(),
                    obj.get("context_window").cloned().unwrap_or(Value::Null),
                );
                entry.insert(
                    "default_reasoning_level".into(),
                    obj.get("default_reasoning_level")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                entry.insert(
                    "default_reasoning_summary".into(),
                    obj.get("default_reasoning_summary")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                entry.insert(
                    "supports_reasoning_summaries".into(),
                    obj.get("supports_reasoning_summaries")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                entry.insert(
                    "additional_speed_tiers".into(),
                    json!(gml_llm::GameSpeed::advertised(raw)),
                );
                let levels = json!(gml_config::supported_reasoning_efforts(Some(obj)));
                entry.insert("supported_reasoning_levels".into(), levels);
                entry.insert(
                    "default_verbosity".into(),
                    obj.get("default_verbosity").cloned().unwrap_or(Value::Null),
                );
                entry.insert(
                    "support_verbosity".into(),
                    obj.get("support_verbosity").cloned().unwrap_or(Value::Null),
                );
                if let Some(lite) = obj.get("use_responses_lite").and_then(Value::as_bool) {
                    entry.insert("use_responses_lite".into(), Value::Bool(lite));
                }
                entry.insert(
                    "tool_mode".into(),
                    obj.get("tool_mode").cloned().unwrap_or(Value::Null),
                );
                models.push(Value::Object(entry));
            }
        }
        // Match the current Codex picker: supported models first, then lower
        // server priority values first (the 5.6 family is currently 1..3).
        sort_models_for_picker(&mut models);
        Ok(models)
    }
}

/// `_usage_stats(usage, elapsed_ms)` — normalize Responses usage to the `_meta`
/// shape (durations in nanoseconds).
pub fn usage_stats(usage: Option<&Value>, elapsed_ms: Option<f64>) -> Map<String, Value> {
    let empty = Value::Object(Map::new());
    let usage = usage.unwrap_or(&empty);
    // prompt = int(usage.get("input_tokens") or usage.get("prompt_tokens") or 0)
    let prompt = first_int(usage, &["input_tokens", "prompt_tokens"]);
    let output = first_int(usage, &["output_tokens", "completion_tokens"]);
    // details = usage.get("input_tokens_details") or usage.get("prompt_tokens_details") or {}
    let details = usage
        .get("input_tokens_details")
        .filter(|v| is_truthy(v))
        .or_else(|| usage.get("prompt_tokens_details").filter(|v| is_truthy(v)));
    let cached = match details {
        Some(Value::Object(d)) => d
            .get("cached_tokens")
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
            .unwrap_or(0),
        _ => 0,
    };
    let elapsed_ns = ((elapsed_ms.unwrap_or(0.0)) * 1e6) as i64;
    let mut s = Map::new();
    s.insert("prompt_eval_count".into(), Value::from(prompt));
    s.insert("eval_count".into(), Value::from(output));
    s.insert("cached_tokens".into(), Value::from(cached));
    s.insert("prompt_eval_duration".into(), Value::from(0));
    s.insert("eval_duration".into(), Value::from(elapsed_ns));
    s.insert("total_duration".into(), Value::from(elapsed_ns));
    s.insert("load_duration".into(), Value::from(0));
    s
}

/// `_json_event(text)` — parse one SSE JSON payload.
fn json_event(text: &str) -> Result<Value, AttemptError> {
    serde_json::from_str::<Value>(text).map_err(|e| {
        let error = BackendError::new(format!("Codex returned invalid SSE JSON: {e}"));
        if e.is_eof() {
            AttemptError::interrupted(error)
        } else {
            error.into()
        }
    })
}

/// `_redacted_provider_error(status_code, body)`.
fn redacted_provider_error(status_code: u16, body: &str) -> String {
    let compact = body.replace('\n', " ");
    let compact = compact.trim();
    let compact = if compact.chars().count() > 2000 {
        let truncated: String = compact.chars().take(2000).collect();
        format!("{truncated}...")
    } else {
        compact.to_string()
    };
    format!("Codex API error {status_code}: {compact}")
}

fn first_int(obj: &Value, keys: &[&str]) -> i64 {
    for key in keys {
        if let Some(v) = obj.get(*key) {
            if is_truthy(v) {
                if let Some(n) = v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)) {
                    return n;
                }
            }
        }
    }
    0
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

/// Does any Responses `input` item mention "json" (case-insensitive)? Scans
/// message text parts and `function_call_output` payloads — the fields the
/// Responses API json_object validation reads.
fn input_items_mention_json(items: &[Value]) -> bool {
    items.iter().any(|item| {
        if let Some(output) = item.get("output").and_then(Value::as_str) {
            if output.to_lowercase().contains("json") {
                return true;
            }
        }
        match item.get("content") {
            Some(Value::Array(parts)) => parts.iter().any(|part| {
                part.get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.to_lowercase().contains("json"))
            }),
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn pending_models_do_not_cross_credential_or_account_changes() {
        let protocols = ModelProtocols::default();
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer first"));
        let first = protocols.lookup(&headers);
        assert!(Arc::ptr_eq(&first, &protocols.lookup(&headers)));
        headers.insert("chatgpt-account-id", HeaderValue::from_static("other"));
        let other = protocols.lookup(&headers);
        assert!(!Arc::ptr_eq(&first, &other));
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer second"));
        assert!(!Arc::ptr_eq(&other, &protocols.lookup(&headers)));
    }

    fn test_client() -> CodexClient {
        let cfg = Arc::new(Config::from_env());
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_test_settings.json"),
        ));
        CodexClient::new(cfg, settings)
    }

    #[test]
    fn prompt_cache_key_uses_thread_id_when_unset() {
        let mut cfg = Config::from_env();
        cfg.codex_prompt_cache_key = String::new();
        let cfg = Arc::new(cfg);
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_pck1.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        assert_eq!(client.prompt_cache_key(), client.thread_id());
    }

    #[test]
    fn configured_prompt_cache_namespace_keeps_history_scope() {
        let mut cfg = Config::from_env();
        cfg.codex_prompt_cache_key = "fixed-cache-key".to_string();
        let cfg = Arc::new(cfg);
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_pck2.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        assert_eq!(
            client.prompt_cache_key(),
            format!("fixed-cache-key:{}", client.thread_id())
        );
        assert_ne!(client.prompt_cache_key(), client.thread_id());

        let before = client.prompt_cache_key();
        client.set_model("gpt-cache-scope-rotated");
        assert_ne!(client.prompt_cache_key(), before);
    }

    #[test]
    fn set_session_identity_overrides_only_nonempty() {
        let client = test_client();
        let orig_session = client.session_id();
        let orig_thread = client.thread_id();
        client.set_session_identity(Some(""), Some("   "));
        assert_eq!(client.session_id(), orig_session);
        assert_eq!(client.thread_id(), orig_thread);
        client.set_session_identity(Some("sess-x"), Some("thr-y"));
        assert_eq!(client.session_id(), "sess-x");
        assert_eq!(client.thread_id(), "thr-y");
        // prompt_cache_key follows the restored thread_id
        assert_eq!(client.prompt_cache_key(), "thr-y");
    }

    #[test]
    fn set_model_trims_and_ignores_empty() {
        let client = test_client();
        let orig = client.model();
        let original_session = client.session_id();
        let original_thread = client.thread_id();
        client.set_model("   ");
        assert_eq!(client.model(), orig);
        assert_eq!(client.session_id(), original_session);
        assert_eq!(client.thread_id(), original_thread);
        client.set_model("  gpt-test  ");
        assert_eq!(client.model(), "gpt-test");
        assert_ne!(client.session_id(), original_session);
        assert_ne!(client.thread_id(), original_thread);
        let changed_session = client.session_id();
        let changed_thread = client.thread_id();
        client.set_model("gpt-test");
        assert_eq!(client.session_id(), changed_session);
        assert_eq!(client.thread_id(), changed_thread);
    }

    #[test]
    fn native_tool_search_capability_is_model_gated() {
        assert!(model_supports_native_tool_search("gpt-5.4"));
        assert!(model_supports_native_tool_search("gpt-5.4-mini"));
        assert!(model_supports_native_tool_search("gpt-5.5"));
        assert!(model_supports_native_tool_search("gpt-5.6-sol"));
        assert!(model_supports_native_tool_search("gpt-5.6-terra"));
        assert!(model_supports_native_tool_search("gpt-5.6-luna"));
        assert!(model_supports_native_tool_search("gpt-6"));
        assert!(!model_supports_native_tool_search("gpt-5.3"));
        assert!(!model_supports_native_tool_search("codex-mini-latest"));
    }

    #[test]
    fn payload_basic_shape_and_cache_key() {
        let mut cfg = Config::from_env();
        cfg.codex_prompt_cache_key = String::new();
        cfg.codex_model = "gpt-test".to_string();
        let cfg = Arc::new(cfg);
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_payload1.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        let messages = serde_json::json!([
            {"role": "system", "content": "S1"},
            {"role": "system", "content": "S2"},
            {"role": "user", "content": "hi"},
        ]);
        let p = client.payload(&messages, None, Some(false), false, Role::Gm.as_str());
        assert_eq!(p.get("model").unwrap(), "gpt-test");
        assert_eq!(p.get("instructions").unwrap(), "S1\n\nS2");
        assert_eq!(p.get("store").unwrap(), &Value::Bool(false));
        assert_eq!(p.get("stream").unwrap(), &Value::Bool(true));
        assert_eq!(
            p.get("prompt_cache_key").unwrap(),
            &Value::String(client.thread_id())
        );
        // no tools -> tool_choice none, parallel false
        assert_eq!(p.get("tool_choice").unwrap(), "none");
        assert_eq!(p.get("parallel_tool_calls").unwrap(), &Value::Bool(false));
        // client_metadata
        assert_eq!(
            p.pointer("/client_metadata/application").unwrap(),
            "taleshift"
        );
        assert_eq!(
            p.pointer("/client_metadata/provider").unwrap(),
            "codex-oauth"
        );
    }

    #[test]
    fn responses_lite_payload_embeds_tools_and_instructions_in_input() {
        let mut cfg = Config::from_env();
        cfg.codex_prompt_cache_key = String::new();
        cfg.codex_model = "gpt-5.6-sol".to_string();
        let cfg = Arc::new(cfg);
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_responses_lite_payload.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        let messages = serde_json::json!([
            {"role": "system", "content": "GM instructions"},
            {"role": "user", "content": "hello"},
        ]);
        let tools = serde_json::json!([{
            "type": "function",
            "function": {
                "name": "roll_dice",
                "description": "Roll dice",
                "parameters": {"type": "object", "properties": {}}
            }
        }]);

        let payload = client.payload(
            &messages,
            Some(&tools),
            Some(true),
            false,
            Role::Gm.as_str(),
        );

        assert!(payload.get("instructions").is_none());
        assert!(payload.get("tools").is_none());
        assert_eq!(
            payload.get("parallel_tool_calls"),
            Some(&Value::Bool(false))
        );
        assert_eq!(payload.pointer("/reasoning/context").unwrap(), "all_turns");

        let input = payload.get("input").and_then(Value::as_array).unwrap();
        assert_eq!(input[0].get("type").unwrap(), "additional_tools");
        assert_eq!(input[0].get("role").unwrap(), "developer");
        assert_eq!(input[0].pointer("/tools/0/name").unwrap(), "roll_dice");
        assert_eq!(input[1].get("role").unwrap(), "developer");
        assert_eq!(
            input[1].pointer("/content/0/text").unwrap(),
            "GM instructions"
        );
        assert_eq!(input[2].get("role").unwrap(), "user");
    }

    #[test]
    fn responses_lite_is_limited_to_gpt_5_6_family() {
        assert!(model_uses_responses_lite("gpt-5.6"));
        assert!(model_uses_responses_lite("gpt-5.6-terra"));
        assert!(!model_uses_responses_lite("gpt-5.5"));
        assert!(!model_uses_responses_lite("gpt-6"));
    }

    #[test]
    fn advertised_protocol_reaches_clients_created_before_discovery() {
        let cfg = Arc::new(Config::from_env());
        let tmp = tempfile::tempdir().unwrap();
        let settings = Arc::new(RuntimeSettings::new(&cfg, tmp.path().join("settings.json")));
        let protocols = Arc::new(ModelProtocols::default());
        let http = Transport::new(&cfg);
        let client = CodexClient::with_shared(cfg, settings, protocols.clone(), http);
        client.set_model("gpt-6.2-sol");
        let messages = json!([{"role":"user","content":"Hello"}]);
        for lite in [true, false] {
            protocols.update(&[json!({"id":"gpt-6.2-sol","use_responses_lite": lite})]);
            let payload = client.payload(&messages, None, None, false, "gm");
            assert_eq!(
                payload.pointer("/input/0/type") == Some(&json!("additional_tools")),
                lite
            );
        }
    }

    #[test]
    fn responses_lite_keeps_required_context_when_reasoning_is_disabled() {
        let mut cfg = Config::from_env();
        cfg.codex_model = "gpt-5.6-luna".to_string();
        let cfg = Arc::new(cfg);
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_responses_lite_no_reasoning.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        let messages = serde_json::json!([{"role": "user", "content": "hello"}]);

        let payload = client.payload(&messages, None, Some(false), false, Role::Npc.as_str());

        assert_eq!(payload.pointer("/reasoning/context").unwrap(), "all_turns");
        assert!(payload.pointer("/reasoning/effort").is_none());
        assert!(payload.pointer("/reasoning/summary").is_none());
        assert_eq!(
            payload.pointer("/include/0").unwrap(),
            "reasoning.encrypted_content"
        );
    }

    #[test]
    fn model_catalog_uses_current_codex_priority_order() {
        let mut models = vec![
            json!({"id": "legacy", "name": "legacy", "supported": true, "priority": 16}),
            json!({"id": "terra", "name": "terra", "supported": true, "priority": 2}),
            json!({"id": "sol", "name": "sol", "supported": true, "priority": 1}),
            json!({"id": "unsupported", "name": "unsupported", "supported": false, "priority": 0}),
        ];

        sort_models_for_picker(&mut models);

        let ids: Vec<&str> = models
            .iter()
            .filter_map(|model| model.get("id").and_then(Value::as_str))
            .collect();
        assert_eq!(ids, vec!["sol", "terra", "legacy", "unsupported"]);
    }

    #[test]
    fn legacy_models_keep_the_standard_responses_shape() {
        let mut cfg = Config::from_env();
        cfg.codex_model = "gpt-5.5".to_string();
        let cfg = Arc::new(cfg);
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_standard_responses_payload.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        let messages = serde_json::json!([
            {"role": "system", "content": "GM instructions"},
            {"role": "user", "content": "hello"},
        ]);
        let tools = serde_json::json!([{
            "type": "function",
            "function": {
                "name": "roll_dice",
                "description": "Roll dice",
                "parameters": {"type": "object", "properties": {}}
            }
        }]);

        let payload = client.payload(
            &messages,
            Some(&tools),
            Some(false),
            false,
            Role::Gm.as_str(),
        );

        assert_eq!(payload.get("instructions").unwrap(), "GM instructions");
        assert_eq!(payload.pointer("/tools/0/name").unwrap(), "roll_dice");
        assert_eq!(payload.pointer("/input/0/role").unwrap(), "user");
        assert!(payload
            .get("input")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .all(|item| item.get("type").and_then(Value::as_str) != Some("additional_tools")));
    }

    #[test]
    fn payload_uses_compact_model_only_for_compact_role() {
        let mut cfg = Config::from_env();
        cfg.codex_prompt_cache_key = String::new();
        cfg.codex_model = "gpt-main".to_string();
        cfg.codex_compact_model = "gpt-mini-compact".to_string();
        let cfg = Arc::new(cfg);
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_compact_model.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        let messages = serde_json::json!([{"role": "user", "content": "hi"}]);

        let gm = client.payload(&messages, None, Some(false), false, Role::Gm.as_str());
        assert_eq!(gm.get("model").unwrap(), "gpt-main");

        let compact = client.payload(&messages, None, Some(true), false, Role::Compact.as_str());
        assert_eq!(compact.get("model").unwrap(), "gpt-mini-compact");
    }

    #[test]
    fn image_prompts_use_the_selected_model_and_independent_reasoning_effort() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.codex_compact_model = "compact-model".into();
        let cfg = Arc::new(cfg);
        let settings = Arc::new(RuntimeSettings::new(&cfg, dir.path().join("settings.json")));
        let client = CodexClient::new(cfg, settings.clone());
        client.set_model("prompt-model");
        let messages = serde_json::json!([{"role":"user","content":"draw"}]);
        for effort in ["high", "none", "default"] {
            settings.update(serde_json::json!({"image_prompt_reasoning_effort":effort,"gm_reasoning_effort":"medium","compact_reasoning_effort":"low"}).as_object());
            let payload = client.payload(
                &messages,
                None,
                Some(true),
                true,
                Role::ImagePrompt.as_str(),
            );
            assert_eq!(payload["model"], "prompt-model");
            assert_eq!(
                payload["reasoning"]["effort"].as_str(),
                (effort != "default").then_some(effort)
            );
        }
    }

    #[test]
    fn architect_effort_is_local_to_its_client() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Arc::new(Config::from_env());
        let settings = Arc::new(RuntimeSettings::new(&cfg, dir.path().join("settings.json")));
        settings.update(json!({"gm_reasoning_effort": "low"}).as_object());
        let architect = CodexClient::new(cfg.clone(), settings.clone());
        let gm = CodexClient::new(cfg, settings);
        for effort in ["high", "default", "none"] {
            architect.set_reasoning_effort(effort);
            let request = architect.payload(&json!([]), None, Some(true), false, "gm");
            assert_eq!(
                request["reasoning"]["effort"].as_str(),
                (effort != "default").then_some(effort)
            );
            assert_eq!(
                gm.payload(&json!([]), None, Some(true), false, "gm")["reasoning"]["effort"],
                "low"
            );
        }
    }

    #[test]
    fn payload_reasoning_sets_include_encrypted() {
        let cfg = Arc::new(Config::from_env());
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_payload2.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        let messages = serde_json::json!([{"role": "user", "content": "hi"}]);
        // think=true with GM role (default effort low) -> reasoning present
        let p = client.payload(&messages, None, Some(true), false, Role::Gm.as_str());
        assert!(p.get("reasoning").is_some());
        assert_eq!(
            p.get("include").unwrap(),
            &serde_json::json!(["reasoning.encrypted_content"])
        );
        // include empty when no reasoning (think=false)
        let p2 = client.payload(&messages, None, Some(false), false, Role::Gm.as_str());
        assert_eq!(p2.get("include").unwrap(), &serde_json::json!([]));
        assert!(p2.get("reasoning").is_none());
    }

    #[test]
    fn payload_json_mode_sets_json_object_text_format() {
        let cfg = Arc::new(Config::from_env());
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_payload3.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        let messages = serde_json::json!([{"role": "user", "content": "hi"}]);
        let p = client.payload(&messages, None, Some(true), true, Role::Gm.as_str());
        assert_eq!(p.pointer("/text/format/type").unwrap(), "json_object");
        assert!(p.pointer("/text/format/name").is_none());
        assert!(p.pointer("/text/format/strict").is_none());
        assert!(p.pointer("/text/format/schema").is_none());
        // "hi" carries no "json": the client must append the input hint the
        // Responses API requires for json_object mode (it ignores instructions).
        let input = p.get("input").unwrap().as_array().unwrap();
        assert_eq!(input.len(), 2);
        let hint = input.last().unwrap();
        assert_eq!(hint.pointer("/role").unwrap(), "user");
        assert_eq!(
            hint.pointer("/content/0/text").unwrap(),
            "Return the result strictly as a JSON object."
        );
    }

    #[test]
    fn payload_json_mode_skips_hint_when_input_mentions_json() {
        let cfg = Arc::new(Config::from_env());
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_payload4.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        let messages = serde_json::json!([
            {"role": "system", "content": "Return JSON only."},
            {"role": "user", "content": "Верни ответ как JSON-объект: {\"moves\":[]}"},
        ]);
        let p = client.payload(&messages, None, Some(false), true, Role::Gm.as_str());
        let input = p.get("input").unwrap().as_array().unwrap();
        assert_eq!(input.len(), 1);
    }

    #[test]
    fn payload_without_json_mode_never_appends_json_hint() {
        let cfg = Arc::new(Config::from_env());
        let settings = Arc::new(RuntimeSettings::new(
            &cfg,
            std::env::temp_dir().join("gml_codex_payload5.json"),
        ));
        let client = CodexClient::new(cfg, settings);
        let messages = serde_json::json!([{"role": "user", "content": "hi"}]);
        let p = client.payload(&messages, None, Some(false), false, Role::Gm.as_str());
        let input = p.get("input").unwrap().as_array().unwrap();
        assert_eq!(input.len(), 1);
    }

    #[test]
    fn usage_stats_shape() {
        let usage = serde_json::json!({
            "input_tokens": 100,
            "output_tokens": 20,
            "input_tokens_details": {"cached_tokens": 64}
        });
        let s = usage_stats(Some(&usage), Some(1000.0));
        assert_eq!(s.get("prompt_eval_count").unwrap(), &Value::from(100));
        assert_eq!(s.get("eval_count").unwrap(), &Value::from(20));
        assert_eq!(s.get("cached_tokens").unwrap(), &Value::from(64));
        assert_eq!(s.get("prompt_eval_duration").unwrap(), &Value::from(0));
        // elapsed_ns = 1000ms * 1e6 = 1_000_000_000
        assert_eq!(
            s.get("eval_duration").unwrap(),
            &Value::from(1_000_000_000i64)
        );
        assert_eq!(
            s.get("total_duration").unwrap(),
            &Value::from(1_000_000_000i64)
        );
        assert_eq!(s.get("load_duration").unwrap(), &Value::from(0));
        // key order
        let out = serde_json::to_string(&Value::Object(s)).unwrap();
        assert_eq!(
            out,
            r#"{"prompt_eval_count":100,"eval_count":20,"cached_tokens":64,"prompt_eval_duration":0,"eval_duration":1000000000,"total_duration":1000000000,"load_duration":0}"#
        );
    }

    #[test]
    fn usage_stats_prompt_tokens_fallback() {
        let usage = serde_json::json!({"prompt_tokens": 5, "completion_tokens": 2});
        let s = usage_stats(Some(&usage), None);
        assert_eq!(s.get("prompt_eval_count").unwrap(), &Value::from(5));
        assert_eq!(s.get("eval_count").unwrap(), &Value::from(2));
        assert_eq!(s.get("cached_tokens").unwrap(), &Value::from(0));
    }

    #[test]
    fn redacted_error_truncates() {
        let body = "x".repeat(2500);
        let msg = redacted_provider_error(500, &body);
        assert!(msg.starts_with("Codex API error 500: "));
        assert!(msg.ends_with("..."));
    }
}
