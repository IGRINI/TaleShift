use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::{Stream, StreamExt};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, USER_AGENT};
use reqwest::{Client, Response, StatusCode};
use serde_json::{json, Map, Value};

use gml_llm::retry::{connection_cause, AttemptError, ResponseAttempt};
use gml_llm::{
    Backend, BackendError, ChatOutput, ChatStreamOutput, DeltaSink, JsonStreamOutput,
    SessionIdentity,
};

use crate::config::is_grok_47_model;
use crate::oauth::{is_region_denied, OAuthCredential, OAuthError, SuperGrokOAuth};
use crate::protocol::{attach_reasoning_items, build_request, raw_tool_calls};
use crate::stream::{StreamAccumulator, StreamDelta, StreamResult};
use crate::{SuperGrokConfig, DEFAULT_MODEL_ID};

const MODEL_CATALOG_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MIN_RESPONSES_EVENT_TIMEOUT: Duration = Duration::from_secs(900);

pub struct SuperGrokClient {
    config: Arc<SuperGrokConfig>,
    settings: Option<Arc<gml_config::RuntimeSettings>>,
    http: Client,
    oauth: SuperGrokOAuth,
    model: Mutex<String>,
    reasoning_effort: Mutex<Option<String>>,
    game_speed: Mutex<gml_llm::GameSpeed>,
    model_cache: crate::connector::SharedModels,
    identity: SessionIdentity,
    call_log: Mutex<Vec<Map<String, Value>>>,
}

impl SuperGrokClient {
    pub fn new(config: Arc<SuperGrokConfig>) -> Result<Self, OAuthError> {
        let http = Self::build_http_client()?;
        Self::with_http(config, http)
    }

    pub(crate) fn build_http_client() -> Result<Client, OAuthError> {
        Client::builder()
            .connect_timeout(Duration::from_secs(15))
            // Endpoint pinning is meaningless if reqwest may follow a redirect
            // and forward OAuth/API credentials to another host.
            .redirect(reqwest::redirect::Policy::none())
            // Responses streams may legitimately run for minutes. Request-level
            // OAuth calls have their own timeout in SuperGrokOAuth.
            .pool_idle_timeout(None)
            .build()
            .map_err(|error| OAuthError::Transport(error.to_string()))
    }

    pub fn with_http(config: Arc<SuperGrokConfig>, http: Client) -> Result<Self, OAuthError> {
        let oauth = SuperGrokOAuth::with_http(config.clone(), http.clone())?;
        Ok(Self::from_parts(
            config,
            http,
            oauth,
            None,
            Default::default(),
        ))
    }

    pub(crate) fn from_parts(
        config: Arc<SuperGrokConfig>,
        http: Client,
        oauth: SuperGrokOAuth,
        settings: Option<Arc<gml_config::RuntimeSettings>>,
        model_cache: crate::connector::SharedModels,
    ) -> Self {
        let model = config.model.trim();
        let model = if model.is_empty() {
            DEFAULT_MODEL_ID
        } else {
            model
        };
        Self {
            reasoning_effort: Mutex::default(),
            game_speed: Mutex::default(),
            model_cache,
            model: Mutex::new(model.to_string()),
            config,
            settings,
            http,
            oauth,
            identity: SessionIdentity::new(),
            call_log: Mutex::new(Vec::new()),
        }
    }

    pub fn oauth(&self) -> &SuperGrokOAuth {
        &self.oauth
    }

    pub fn call_log(&self) -> Vec<Map<String, Value>> {
        self.call_log.lock().expect("call log lock").clone()
    }

    pub fn prompt_cache_key(&self) -> String {
        self.identity
            .prompt_cache_key(self.config.prompt_cache_key.trim())
    }

    pub fn payload(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        json_mode: bool,
        reasoning_role: &str,
    ) -> Value {
        self.request_payload(messages, tools, json_mode, None, reasoning_role)
            .0
    }

    fn request_payload(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        json_mode: bool,
        think: Option<bool>,
        reasoning_role: &str,
    ) -> (Value, String) {
        let model = self.model_for_role(reasoning_role);
        let reasoning_scope = self.thread_id();
        let mut payload = build_request(
            &model,
            messages,
            tools,
            json_mode,
            &self.prompt_cache_key(),
            &reasoning_scope,
        );
        let client_effort = self
            .reasoning_effort
            .lock()
            .expect("reasoning effort lock")
            .clone();
        let image_prompt = reasoning_role == gml_config::Role::ImagePrompt.as_str();
        let requested = client_effort.or_else(|| {
            self.settings
                .as_ref()
                .map(|settings| settings.role_settings(reasoning_role, None).effort)
        });
        let descriptor =
            crate::connector::cached_model(&self.model_cache, self.oauth.auth_epoch(), &model);
        let speed = *self.game_speed.lock().expect("game speed lock");
        if let Some(tier) = descriptor
            .as_ref()
            .and_then(|d| speed.service_tier(reasoning_role, &d.supported_speeds))
        {
            payload["service_tier"] = json!(tier);
        }
        let supported = descriptor
            .and_then(|d| d.supported_reasoning_efforts)
            .unwrap_or_else(|| crate::config::fallback_efforts(&model));
        let explicit = requested
            .as_deref()
            .filter(|level| think != Some(false) && supported.iter().any(|effort| effort == level));
        let default = if think == Some(false) || image_prompt {
            "low"
        } else {
            "medium"
        };
        let fallback = (is_grok_47_model(&model)
            && supported.iter().any(|effort| effort == default))
        .then_some(default);
        if let Some(level) = explicit.or(fallback) {
            payload["reasoning"] = json!({"effort": level});
        }
        (payload, reasoning_scope)
    }

    pub(crate) async fn list_models_inner(&self) -> Result<Vec<Value>, BackendError> {
        let response = self.send_models_request().await?;
        let body: Value = response.json().await.map_err(BackendError::new)?;
        Self::model_rows(&body)
    }

    pub(crate) fn model_rows(body: &Value) -> Result<Vec<Value>, BackendError> {
        let items = body
            .get("data")
            .or_else(|| body.get("models"))
            .and_then(Value::as_array)
            .ok_or_else(|| BackendError::new("SuperGrok returned an invalid model catalog"))?;
        let mut models = Vec::new();
        for item in items {
            let Some(id) = item
                .get("id")
                .or_else(|| item.get("model"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
            else {
                continue;
            };
            if !is_responses_language_model(item, id) {
                continue;
            }
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(id);
            let mut model = Map::new();
            model.insert("id".into(), Value::String(id.to_string()));
            model.insert("name".into(), Value::String(name.to_string()));
            model.insert("supported".into(), Value::Bool(true));
            model.insert(
                "additional_speed_tiers".into(),
                json!(gml_llm::GameSpeed::advertised(item)),
            );
            let efforts = item
                .as_object()
                .and_then(gml_config::advertised_reasoning_efforts)
                .unwrap_or_else(|| crate::config::fallback_efforts(id));
            model.insert("supported_reasoning_efforts".into(), json!(efforts));
            if let Some(context) = item
                .get("context_window")
                .or_else(|| item.get("max_context_window"))
                .or_else(|| item.get("context_length"))
                .cloned()
            {
                model.insert("context_window".into(), context);
            }
            models.push(Value::Object(model));
        }
        Ok(models)
    }

    async fn send_models_request(&self) -> Result<Response, BackendError> {
        let mut rejected_access_token = None;
        for auth_attempt in 0..2 {
            let auth_epoch = self.oauth.begin_request().map_err(BackendError::new)?;
            let credential = match rejected_access_token.as_deref() {
                Some(rejected) => self.oauth.refresh_after_unauthorized(rejected).await,
                None => self.oauth.ensure_fresh(false).await,
            }
            .map_err(BackendError::new)?;
            let url = self.config.models_url();
            let headers = self.headers(&credential, false)?;
            let mut sink = gml_llm::NullSink;
            let mut attempt = ResponseAttempt::new("xai-models", &mut sink).with_limit(1);
            let response = self
                .send_with_transient_retry(&mut attempt, auth_epoch, || {
                    self.http
                        .get(&url)
                        .headers(headers.clone())
                        .timeout(MODEL_CATALOG_REQUEST_TIMEOUT)
                })
                .await?;
            if response.status() == StatusCode::UNAUTHORIZED && auth_attempt == 0 {
                rejected_access_token = Some(credential.access_token);
                continue;
            }
            if !response.status().is_success() {
                return Err(provider_response_error(response).await);
            }
            return Ok(response);
        }
        Err(BackendError::new("SuperGrok authentication failed"))
    }

    async fn collect_stream(
        &self,
        payload: &Value,
        sink: &mut (dyn DeltaSink + Send),
        content_only: bool,
    ) -> Result<(StreamResult, f64), BackendError> {
        let started = Instant::now();
        let auth_epoch = self.oauth.begin_request().map_err(BackendError::new)?;
        let mut attempt = ResponseAttempt::new("xai", sink);
        let mut rejected_access_token: Option<String> = None;
        let mut authentication_retry_attempted = false;
        let mut reasoning_retry_attempted = false;
        let mut request_payload = payload.clone();
        loop {
            self.ensure_request_epoch(auth_epoch)?;
            let credential = match rejected_access_token.take() {
                Some(ref rejected) => self.oauth.refresh_after_unauthorized(rejected).await,
                None => self.oauth.ensure_fresh(false).await,
            }
            .map_err(BackendError::new)?;
            let url = self.config.responses_url();
            let headers = self.headers(&credential, true)?;
            let response = self
                .send_with_transient_retry(&mut attempt, auth_epoch, || {
                    self.http
                        .post(&url)
                        .headers(headers.clone())
                        .json(&request_payload)
                })
                .await?;
            if response.status() == StatusCode::UNAUTHORIZED && !authentication_retry_attempted {
                authentication_retry_attempted = true;
                rejected_access_token = Some(credential.access_token);
                continue;
            }
            if response.status().is_success() {
                let result = self
                    .read_response(response, &mut attempt, content_only)
                    .await;
                self.ensure_request_epoch(auth_epoch)?;
                match result {
                    Ok(mut result) => {
                        result.reset_reasoning_before = reasoning_retry_attempted;
                        return Ok((result, started.elapsed().as_secs_f64() * 1_000.0));
                    }
                    Err(error) => {
                        attempt.retry(error).await?;
                        continue;
                    }
                }
            }
            if response.status() == StatusCode::BAD_REQUEST
                && !reasoning_retry_attempted
                && has_reasoning_replay(&request_payload)
            {
                let status = response.status();
                let retry_after = retry_after_header(&response);
                let body = error_body(response).await;
                if invalid_encrypted_content(status, &body) {
                    request_payload = without_reasoning_replay(&request_payload);
                    reasoning_retry_attempted = true;
                    continue;
                }
                return Err(provider_error_from_body(status, retry_after, &body));
            }
            return Err(provider_response_error(response).await);
        }
    }

    async fn send_with_transient_retry<F>(
        &self,
        attempt: &mut ResponseAttempt<'_>,
        auth_epoch: u64,
        mut request: F,
    ) -> Result<Response, BackendError>
    where
        F: FnMut() -> reqwest::RequestBuilder,
    {
        loop {
            self.ensure_request_epoch(auth_epoch)?;
            let result = tokio::time::timeout(
                self.config.effective_responses_idle_timeout(),
                request().send(),
            )
            .await;
            self.ensure_request_epoch(auth_epoch)?;
            let failure = match result {
                Err(_) => AttemptError::interrupted("SuperGrok response headers timed out"),
                Ok(Ok(response)) => {
                    let status = response.status();
                    if status.is_success()
                        || matches!(status, StatusCode::UNAUTHORIZED | StatusCode::BAD_REQUEST)
                    {
                        return Ok(response);
                    }
                    let after = retry_after_header(&response);
                    AttemptError::http(
                        status.as_u16(),
                        after.as_deref(),
                        provider_response_error(response).await,
                    )
                }
                Ok(Err(error))
                    if (error.is_connect() || error.is_timeout() || error.is_request())
                        && connection_cause(&error).is_some() =>
                {
                    AttemptError::interrupted(error)
                }
                Ok(Err(error)) => return Err(BackendError::new(error)),
            };
            attempt.retry(failure).await?;
        }
    }

    fn ensure_request_epoch(&self, auth_epoch: u64) -> Result<(), BackendError> {
        if self.oauth.request_epoch_is_current(auth_epoch) {
            Ok(())
        } else {
            Err(BackendError::new(
                "SuperGrok authentication changed while the request was waiting; retry the action",
            ))
        }
    }

    fn headers(
        &self,
        credential: &OAuthCredential,
        stream: bool,
    ) -> Result<HeaderMap, BackendError> {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", credential.access_token.trim()))
                .map_err(BackendError::new)?,
        );
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(&self.config.user_agent).map_err(BackendError::new)?,
        );
        headers.insert(
            HeaderName::from_static("x-grok-conv-id"),
            HeaderValue::from_str(&self.identity.session_id()).map_err(BackendError::new)?,
        );
        if stream {
            headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        } else {
            headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        }
        Ok(headers)
    }

    async fn read_response(
        &self,
        response: Response,
        sink: &mut (dyn DeltaSink + Send),
        content_only: bool,
    ) -> Result<StreamResult, AttemptError> {
        let is_sse = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"));
        let idle_timeout = self.config.effective_responses_idle_timeout();
        if !is_sse {
            let bytes = tokio::time::timeout(idle_timeout, response.bytes())
                .await
                .map_err(|_| AttemptError::interrupted("SuperGrok response body timed out"))?
                .map_err(AttemptError::interrupted)?;
            let response_value: Value = serde_json::from_slice(&bytes).map_err(|error| {
                if error.is_eof() {
                    AttemptError::interrupted(error)
                } else {
                    BackendError::new(error).into()
                }
            })?;
            let mut accumulator = StreamAccumulator::default();
            accumulator
                .handle(&json!({"type": "response.completed", "response": response_value}))
                .map_err(BackendError::new)?;
            return Ok(accumulator.finish());
        }
        collect_sse_body(
            response.bytes_stream(),
            idle_timeout,
            MIN_RESPONSES_EVENT_TIMEOUT.max(idle_timeout),
            sink,
            content_only,
        )
        .await
    }

    fn remember(&self, label: &str, usage: Option<&Value>, elapsed_ms: f64) -> Map<String, Value> {
        let stats = usage_stats(usage, elapsed_ms);
        let mut row = stats.clone();
        row.insert("label".into(), Value::String(label.to_string()));
        let tokens = row
            .get("prompt_eval_count")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            + row.get("eval_count").and_then(Value::as_i64).unwrap_or(0);
        row.insert("tokens".into(), Value::from(tokens));
        self.call_log.lock().expect("call log lock").push(row);
        stats
    }
}

#[async_trait]
impl Backend for SuperGrokClient {
    fn connector_id(&self) -> &str {
        "xai"
    }

    fn model(&self) -> String {
        self.model.lock().expect("model lock").clone()
    }

    fn model_for_role(&self, reasoning_role: &str) -> String {
        let compact = self.config.compact_model.trim();
        if reasoning_role == "compact" && !compact.is_empty() {
            compact.to_owned()
        } else {
            self.model()
        }
    }

    fn set_game_speed(&self, speed: gml_llm::GameSpeed) {
        *self.game_speed.lock().expect("game speed lock") = speed;
    }

    fn set_reasoning_effort(&self, effort: &str) {
        *self.reasoning_effort.lock().expect("reasoning effort lock") = Some(effort.to_owned());
    }

    fn set_model(&self, model: &str) {
        let model = model.trim();
        if model.is_empty() {
            return;
        }
        let changed = {
            let mut current = self.model.lock().expect("model lock");
            if *current == model {
                false
            } else {
                *current = model.to_string();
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
        SuperGrokClient::prompt_cache_key(self)
    }

    async fn list_models(&self) -> Vec<Value> {
        self.list_models_inner().await.unwrap_or_default()
    }

    async fn chat(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think: Option<bool>,
        reasoning_role: &str,
    ) -> Result<ChatOutput, BackendError> {
        let (payload, reasoning_scope) =
            self.request_payload(messages, tools, false, think, reasoning_role);
        let mut sink = gml_llm::NullSink;
        let (result, elapsed_ms) = self.collect_stream(&payload, &mut sink, false).await?;
        self.remember("chat", result.usage.as_ref(), elapsed_ms);
        Ok(chat_output(result, &reasoning_scope))
    }

    async fn chat_json(
        &self,
        messages: &Value,
        think: Option<bool>,
        reasoning_role: &str,
    ) -> Result<Map<String, Value>, BackendError> {
        let (payload, _) = self.request_payload(messages, None, true, think, reasoning_role);
        let mut sink = gml_llm::NullSink;
        let (result, elapsed_ms) = self.collect_stream(&payload, &mut sink, true).await?;
        self.remember("chat_json", result.usage.as_ref(), elapsed_ms);
        Ok(object_from_text(&result.content))
    }

    async fn summarize(&self, text: &str, proper_nouns: &[String]) -> Result<String, BackendError> {
        let noun_rule = gml_prompts::gm_compact_connector_proper_nouns_line(proper_nouns);
        let system = gml_prompts::render_gm_compact_system(&noun_rule);
        let clipped = text
            .chars()
            .take(self.config.compact_input_chars)
            .collect::<String>();
        let output = self
            .chat(
                &json!([
                    {"role": "system", "content": system},
                    {"role": "user", "content": clipped}
                ]),
                None,
                Some(true),
                "compact",
            )
            .await?;
        Ok(output.content.trim().to_string())
    }

    async fn chat_stream(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think: Option<bool>,
        reasoning_role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<ChatStreamOutput, BackendError> {
        let (payload, reasoning_scope) =
            self.request_payload(messages, tools, false, think, reasoning_role);
        let (result, elapsed_ms) = self.collect_stream(&payload, sink, false).await?;
        let stats = self.remember("chat_stream", result.usage.as_ref(), elapsed_ms);
        let output = chat_output(result, &reasoning_scope);
        Ok(ChatStreamOutput {
            thinking: output.thinking,
            content: output.content,
            calls: output.calls,
            assistant_msg: output.assistant_msg,
            stats,
        })
    }

    async fn chat_json_stream(
        &self,
        messages: &Value,
        think: Option<bool>,
        reasoning_role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<JsonStreamOutput, BackendError> {
        let (payload, _) = self.request_payload(messages, None, true, think, reasoning_role);
        let mut input = payload["input"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["role"] == "user")
            .flat_map(|item| item["content"].as_array().into_iter().flatten())
            .filter(|part| part["type"] == "input_text")
            .filter_map(|part| part["text"].as_str());
        sink.json_request(
            payload["model"].as_str().unwrap_or_default(),
            payload["instructions"].as_str().unwrap_or_default(),
            &mut input,
            payload["reasoning"]["effort"].as_str(),
        );
        let (result, elapsed_ms) = self.collect_stream(&payload, sink, true).await?;
        let stats = self.remember("chat_json_stream", result.usage.as_ref(), elapsed_ms);
        Ok(JsonStreamOutput {
            data: object_from_text(&result.content),
            stats,
        })
    }
}

fn chat_output(result: StreamResult, reasoning_scope: &str) -> ChatOutput {
    let raw = raw_tool_calls(&result.calls);
    let raw_value = Value::Array(raw);
    let mut assistant_msg = gml_llm::assistant_msg(&result.content, Some(&raw_value));
    attach_reasoning_items(
        &mut assistant_msg,
        reasoning_scope,
        &result.reasoning_items,
        result.reset_reasoning_before,
    );
    ChatOutput {
        thinking: gml_llm::think(Some(&result.thinking)),
        content: gml_llm::clean(&result.content),
        calls: gml_llm::parse_tool_calls(Some(&raw_value)),
        assistant_msg,
    }
}

fn object_from_text(text: &str) -> Map<String, Value> {
    gml_llm::loads_value(text)
        .as_object()
        .cloned()
        .unwrap_or_default()
}

async fn collect_sse_body<S, B, E>(
    stream: S,
    idle_timeout: Duration,
    event_timeout: Duration,
    sink: &mut (dyn DeltaSink + Send),
    content_only: bool,
) -> Result<StreamResult, AttemptError>
where
    S: Stream<Item = Result<B, E>>,
    B: AsRef<[u8]>,
    E: std::fmt::Display,
{
    futures_util::pin_mut!(stream);
    let mut accumulator = StreamAccumulator::default();
    let mut buffer = Vec::<u8>::new();
    let mut data_lines = Vec::<String>::new();
    let mut saw_event = false;
    let mut ended = false;
    let started = tokio::time::Instant::now();
    let mut idle_deadline = started + idle_timeout;
    let mut event_deadline = started + event_timeout;

    'body: loop {
        let next = tokio::time::timeout_at(idle_deadline.min(event_deadline), stream.next())
            .await
            .map_err(|_| {
                if event_deadline <= idle_deadline {
                    return AttemptError::interrupted(format!(
                        "SuperGrok sent no Responses events for {:.1} seconds",
                        event_timeout.as_secs_f64()
                    ));
                }
                AttemptError::interrupted(format!(
                    "SuperGrok Responses stream was idle for {:.1} seconds without a complete SSE event or keepalive",
                    idle_timeout.as_secs_f64()
                ))
            })?;
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk.map_err(AttemptError::interrupted)?;
        buffer.extend_from_slice(chunk.as_ref());
        while let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
            let raw = buffer.drain(..=position).collect::<Vec<_>>();
            let line = trim_sse_line(&raw);
            let completed_event = line.is_empty() && !data_lines.is_empty();
            if handle_sse_line(
                line,
                &mut data_lines,
                &mut accumulator,
                sink,
                content_only,
                &mut saw_event,
            )? {
                ended = true;
                break 'body;
            }
            if completed_event {
                let now = tokio::time::Instant::now();
                event_deadline = now + event_timeout;
                idle_deadline = now + idle_timeout;
            } else if line.starts_with(':') {
                idle_deadline = tokio::time::Instant::now() + idle_timeout;
            }
        }
    }
    if !ended && !buffer.is_empty() {
        let line = trim_sse_line(&buffer);
        ended = handle_sse_line(
            line,
            &mut data_lines,
            &mut accumulator,
            sink,
            content_only,
            &mut saw_event,
        )?;
    }
    if !ended && !data_lines.is_empty() {
        ended = flush_sse_event(
            &mut data_lines,
            &mut accumulator,
            sink,
            content_only,
            &mut saw_event,
        )?;
    }
    if !saw_event {
        return Err(AttemptError::interrupted(
            "SuperGrok returned an empty Responses stream",
        ));
    }
    if !ended {
        return Err(AttemptError::interrupted(
            "SuperGrok Responses stream ended before completion",
        ));
    }
    Ok(accumulator.finish())
}

fn trim_sse_line(raw: &[u8]) -> &str {
    let raw = raw.strip_suffix(b"\n").unwrap_or(raw);
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    std::str::from_utf8(raw).unwrap_or_default()
}

fn handle_sse_line(
    line: &str,
    data_lines: &mut Vec<String>,
    accumulator: &mut StreamAccumulator,
    sink: &mut (dyn DeltaSink + Send),
    content_only: bool,
    saw_event: &mut bool,
) -> Result<bool, AttemptError> {
    if line.is_empty() {
        return flush_sse_event(data_lines, accumulator, sink, content_only, saw_event);
    }
    if let Some(data) = line.strip_prefix("data:") {
        data_lines.push(data.strip_prefix(' ').unwrap_or(data).to_string());
    }
    Ok(false)
}

fn flush_sse_event(
    data_lines: &mut Vec<String>,
    accumulator: &mut StreamAccumulator,
    sink: &mut (dyn DeltaSink + Send),
    content_only: bool,
    saw_event: &mut bool,
) -> Result<bool, AttemptError> {
    if data_lines.is_empty() {
        return Ok(false);
    }
    let payload = data_lines.join("\n");
    data_lines.clear();
    if payload == "[DONE]" {
        if accumulator.done {
            return Ok(true);
        }
        return Err(AttemptError::interrupted(
            "SuperGrok ended the Responses stream before response.completed",
        ));
    }
    let event: Value = serde_json::from_str(&payload).map_err(|error| {
        let message = BackendError::new(format!("SuperGrok returned invalid SSE JSON: {error}"));
        if error.is_eof() {
            AttemptError::interrupted(message)
        } else {
            message.into()
        }
    })?;
    if !event.is_object() {
        return Err(BackendError::new("SuperGrok returned a non-object SSE event").into());
    }
    *saw_event = true;
    for delta in accumulator
        .handle(&event)
        .map_err(|error| AttemptError::event(&event, BackendError::new(error)))?
    {
        match delta {
            StreamDelta::Thinking(text) if !content_only => {
                sink.emit(gml_llm::channel::THINKING, &text)
            }
            StreamDelta::Content(text) => sink.emit(gml_llm::channel::CONTENT, &text),
            StreamDelta::Thinking(_) => {}
        }
    }
    Ok(accumulator.done)
}

fn has_reasoning_replay(payload: &Value) -> bool {
    payload
        .get("input")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items
                .iter()
                .any(|item| item.get("type").and_then(Value::as_str) == Some("reasoning"))
        })
}

fn without_reasoning_replay(payload: &Value) -> Value {
    let mut payload = payload.clone();
    let Some(input) = payload.get_mut("input").and_then(Value::as_array_mut) else {
        return payload;
    };
    input.retain(|item| item.get("type").and_then(Value::as_str) != Some("reasoning"));
    payload
}

fn invalid_encrypted_content(status: StatusCode, body: &str) -> bool {
    if status != StatusCode::BAD_REQUEST {
        return false;
    }
    let normalized = body.to_ascii_lowercase();
    normalized.contains("invalid_encrypted_content")
        || (normalized.contains("encrypted content for item")
            && normalized.contains("could not be verified"))
        || normalized.contains("could not decrypt the provided encrypted_content")
}

fn retry_after_header(response: &Response) -> Option<String> {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

async fn error_body(response: Response) -> String {
    tokio::time::timeout(Duration::from_secs(5), response.text())
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}

async fn provider_response_error(response: Response) -> BackendError {
    let status = response.status();
    let retry_after = retry_after_header(&response);
    let body = error_body(response).await;
    provider_error_from_body(status, retry_after, &body)
}

fn provider_error_from_body(
    status: StatusCode,
    retry_after: Option<String>,
    body: &str,
) -> BackendError {
    if is_region_denied(status, body) {
        return BackendError::new(OAuthError::RegionUnavailable);
    }
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| {
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .or_else(|| error.as_str())
                })
                .or_else(|| value.get("message").and_then(Value::as_str))
                .map(str::to_string)
        })
        .unwrap_or_else(|| body.split_whitespace().collect::<Vec<_>>().join(" "));
    let message = message.chars().take(2_000).collect::<String>();
    let suffix = retry_after
        .map(|value| format!("; retry after {value}"))
        .unwrap_or_default();
    BackendError::new(format!(
        "SuperGrok API error {}: {}{}",
        status.as_u16(),
        message,
        suffix
    ))
}

fn usage_stats(usage: Option<&Value>, elapsed_ms: f64) -> Map<String, Value> {
    let usage = usage.cloned().unwrap_or_else(|| json!({}));
    let input = integer_field(&usage, &["input_tokens", "prompt_tokens"]);
    let output = integer_field(&usage, &["output_tokens", "completion_tokens"]);
    let cached = usage
        .get("input_tokens_details")
        .or_else(|| usage.get("prompt_tokens_details"))
        .and_then(|details| details.get("cached_tokens"))
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    let elapsed_ns = (elapsed_ms * 1_000_000.0).max(0.0) as i64;
    Map::from_iter([
        ("prompt_eval_count".to_string(), Value::from(input)),
        ("eval_count".to_string(), Value::from(output)),
        ("cached_tokens".to_string(), Value::from(cached)),
        ("prompt_eval_duration".to_string(), Value::from(0)),
        ("eval_duration".to_string(), Value::from(elapsed_ns)),
        ("total_duration".to_string(), Value::from(elapsed_ns)),
        ("load_duration".to_string(), Value::from(0)),
    ])
}

fn integer_field(value: &Value, keys: &[&str]) -> i64 {
    keys.iter()
        .find_map(|key| {
            value
                .get(*key)
                .and_then(|value| value.as_i64().or_else(|| value.as_f64().map(|v| v as i64)))
        })
        .unwrap_or(0)
}

fn is_responses_language_model(item: &Value, id: &str) -> bool {
    if let Some(supported) = item.get("supports_responses").and_then(Value::as_bool) {
        return supported;
    }
    if let Some(output_modalities) = item.get("output_modalities").and_then(Value::as_array) {
        return output_modalities.iter().any(|modality| {
            modality
                .as_str()
                .is_some_and(|value| value.eq_ignore_ascii_case("text"))
        });
    }

    let normalized = id.to_ascii_lowercase();
    let explicitly_non_text = [
        "imagine",
        "image",
        "video",
        "embedding",
        "embed",
        "audio",
        "voice",
    ]
    .iter()
    .any(|marker| normalized.contains(marker));
    if explicitly_non_text {
        return false;
    }

    item.get("completion_text_token_price")
        .is_some_and(Value::is_number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct Sink(Vec<(String, String)>);

    impl DeltaSink for Sink {
        fn emit(&mut self, channel: &str, delta: &str) {
            self.0.push((channel.to_string(), delta.to_string()));
        }
    }

    fn delayed_chunks(
        chunks: Vec<(Duration, Vec<u8>)>,
    ) -> impl Stream<Item = Result<Vec<u8>, std::io::Error>> {
        futures_util::stream::unfold(chunks.into_iter(), |mut chunks| async move {
            let (delay, chunk) = chunks.next()?;
            tokio::time::sleep(delay).await;
            Some((Ok(chunk), chunks))
        })
    }

    #[test]
    fn payload_uses_model_cache_key_and_xai_storage_policy() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = SuperGrokConfig::new(dir.path().join("auth.json"));
        config.model = "grok-test".to_string();
        let client = SuperGrokClient::new(Arc::new(config)).unwrap();
        client.set_session_identity(Some("conversation"), Some("cache-scope"));
        let payload = client.payload(
            &json!([{"role":"user","content":"hello"}]),
            None,
            false,
            "gm",
        );
        assert_eq!(payload["model"], "grok-test");
        assert_eq!(payload["prompt_cache_key"], "cache-scope");
        assert_eq!(payload["store"], false);
    }

    #[test]
    fn grok_47_requests_set_reasoning_effort_explicitly() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = SuperGrokConfig::new(dir.path().join("auth.json"));
        config.model = "grok-4.7".to_string();
        config.compact_model = "grok-4.5".to_string();
        let client = SuperGrokClient::new(Arc::new(config)).unwrap();
        let messages = json!([{"role":"user","content":"hello"}]);

        let (gm, _) = client.request_payload(&messages, None, false, Some(true), "gm");
        let (prelude, _) = client.request_payload(&messages, None, false, Some(false), "gm");
        let (compact, _) = client.request_payload(&messages, None, false, Some(true), "compact");
        assert_eq!(gm["reasoning"]["effort"], "medium");
        assert_eq!(prelude["reasoning"]["effort"], "low");
        assert!(compact.get("reasoning").is_none());

        client.set_reasoning_effort("xhigh");
        assert_eq!(
            client.payload(&messages, None, false, "gm")["reasoning"]["effort"],
            "xhigh"
        );
        client.set_reasoning_effort("default");
        assert_eq!(
            client.payload(&messages, None, false, "gm")["reasoning"]["effort"],
            "medium"
        );
    }

    #[tokio::test]
    async fn json_observer_sees_only_the_final_user_text_instructions_and_model_options() {
        #[derive(Default)]
        struct Capture(Value);
        impl DeltaSink for Capture {
            fn emit(&mut self, _: &str, _: &str) {}
            fn json_request<'a>(
                &mut self,
                model: &str,
                instructions: &str,
                input: &mut dyn Iterator<Item = &'a str>,
                effort: Option<&str>,
            ) {
                self.0 = json!([model, instructions, input.collect::<Vec<_>>(), effort]);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let mut config = SuperGrokConfig::new(dir.path().join("auth.json"));
        config.model = "grok-4.7".to_owned();
        let client = SuperGrokClient::new(Arc::new(config)).unwrap();
        client.set_session_identity(Some("private-thread"), Some("private-cache"));
        client.set_reasoning_effort("high");
        let messages = json!([
            {"role":"system","content":"First"},
            {"role":"system","content":"Second"},
            {"role":"assistant","content":"old reply"},
            {"role":"user","content":"{\"player_input\":\"Hello\"}"}
        ]);
        let mut capture = Capture::default();
        assert!(client
            .chat_json_stream(&messages, Some(true), "gm", &mut capture)
            .await
            .is_err());
        let payload = client.payload(&messages, None, true, "gm");
        assert_eq!(
            capture.0,
            json!([
                "grok-4.7",
                "First\n\nSecond",
                [
                    messages[3]["content"],
                    payload["input"][2]["content"][0]["text"]
                ],
                "high"
            ])
        );
        assert!(capture.0[2][1]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("json"));
    }

    #[test]
    fn prompt_reasoning_follows_settings_and_model_capabilities() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = gml_config::Config::from_env();
        let settings = Arc::new(gml_config::RuntimeSettings::new(
            &cfg,
            dir.path().join("settings.json"),
        ));
        let mut client =
            SuperGrokClient::new(Arc::new(SuperGrokConfig::new(dir.path().join("auth.json"))))
                .unwrap();
        client.settings = Some(settings.clone());
        for (model, selected, sent) in [
            ("grok-4.5", "high", Some("high")),
            ("grok-4.7", "xhigh", Some("xhigh")),
            ("grok-4.7", "default", Some("low")),
            ("grok-4.7", "none", Some("low")),
            ("grok-4.3", "none", Some("none")),
            ("grok-4.5", "default", None),
        ] {
            client.set_model(model);
            settings.update(json!({"image_prompt_reasoning_effort": selected}).as_object());
            let (request, _) = client.request_payload(
                &json!([]),
                None,
                true,
                Some(true),
                gml_config::Role::ImagePrompt.as_str(),
            );
            assert_eq!(request["reasoning"]["effort"].as_str(), sent);
        }
    }

    #[test]
    fn model_change_rotates_provider_cache_identity() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = SuperGrokConfig::new(dir.path().join("auth.json"));
        config.prompt_cache_key = "configured-namespace".to_string();
        let client = SuperGrokClient::new(Arc::new(config)).unwrap();
        client.set_session_identity(Some("conversation"), Some("thread"));
        let original_cache_key = client.prompt_cache_key();
        client.set_model(" grok-next ");
        assert_eq!(client.model(), "grok-next");
        assert_ne!(client.session_id(), "conversation");
        assert_ne!(client.thread_id(), "thread");
        assert_ne!(client.prompt_cache_key(), original_cache_key);
    }

    #[test]
    fn sse_frame_parser_handles_multiline_data_and_done() {
        let mut lines = Vec::new();
        let mut accumulator = StreamAccumulator::default();
        let mut sink = Sink(Vec::new());
        let mut saw = false;
        handle_sse_line(
            "data: {\"type\":\"response.output_text.delta\",",
            &mut lines,
            &mut accumulator,
            &mut sink,
            false,
            &mut saw,
        )
        .unwrap();
        handle_sse_line(
            "data: \"delta\":\"hi\"}",
            &mut lines,
            &mut accumulator,
            &mut sink,
            false,
            &mut saw,
        )
        .unwrap();
        assert!(
            !handle_sse_line("", &mut lines, &mut accumulator, &mut sink, false, &mut saw,)
                .unwrap()
        );
        assert_eq!(sink.0[0].1, "hi");
        lines.push("[DONE]".to_string());
        let error =
            flush_sse_event(&mut lines, &mut accumulator, &mut sink, false, &mut saw).unwrap_err();
        assert!(error.to_string().contains("before response.completed"));

        accumulator
            .handle(&json!({"type":"response.completed","response":{}}))
            .unwrap();
        lines.push("[DONE]".to_string());
        assert!(
            flush_sse_event(&mut lines, &mut accumulator, &mut sink, false, &mut saw,).unwrap()
        );
    }

    #[tokio::test]
    async fn sse_idle_timeout_resets_after_each_complete_event() {
        let chunks = vec![
            (
                Duration::ZERO,
                b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"a\"}\n\n".to_vec(),
            ),
            (
                Duration::from_millis(300),
                b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"b\"}\n\n".to_vec(),
            ),
            (
                Duration::from_millis(300),
                b"data: {\"type\":\"response.completed\",\"response\":{}}\n\n".to_vec(),
            ),
        ];
        let mut sink = Sink(Vec::new());
        let result = collect_sse_body(
            delayed_chunks(chunks),
            Duration::from_millis(500),
            Duration::from_secs(2),
            &mut sink,
            false,
        )
        .await
        .unwrap();

        assert_eq!(result.content, "ab");
    }

    #[tokio::test]
    async fn sse_keepalives_preserve_connection_without_emitting_deltas() {
        let chunks = vec![
            (
                Duration::ZERO,
                b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"a\"}\n\n".to_vec(),
            ),
            (Duration::from_millis(250), b": keepalive\r\n\r\n".to_vec()),
            (Duration::from_millis(250), b": keepalive\n\n".to_vec()),
            (
                Duration::from_millis(250),
                b"data: {\"type\":\"response.completed\",\"response\":{}}\n\n".to_vec(),
            ),
        ];
        let mut sink = Sink(Vec::new());
        let result = collect_sse_body(
            delayed_chunks(chunks),
            Duration::from_millis(500),
            Duration::from_secs(2),
            &mut sink,
            false,
        )
        .await
        .unwrap();
        assert_eq!(result.content, "a");
        assert_eq!(
            sink.0,
            [(gml_llm::channel::CONTENT.to_string(), "a".to_string())]
        );
    }

    #[tokio::test]
    async fn sse_keepalives_cannot_keep_a_stuck_generation_open() {
        let chunks = vec![
            (Duration::ZERO, b": keepalive\n\n".to_vec()),
            (Duration::from_millis(200), b": keepalive\n\n".to_vec()),
            (Duration::from_millis(200), b": keepalive\n\n".to_vec()),
            (Duration::from_millis(200), b": keepalive\n\n".to_vec()),
        ];
        let mut sink = Sink(Vec::new());
        let result = collect_sse_body(
            delayed_chunks(chunks),
            Duration::from_millis(350),
            Duration::from_millis(500),
            &mut sink,
            false,
        )
        .await;
        let Err(error) = result else {
            panic!("keepalives must not extend the deadline for a Responses event");
        };
        assert!(error.to_string().contains("sent no Responses events"));
        assert!(sink.0.is_empty());
    }

    #[tokio::test]
    async fn partial_network_chunks_do_not_reset_sse_idle_timeout() {
        let chunks = vec![
            (
                Duration::ZERO,
                b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"a\"}\n\n".to_vec(),
            ),
            (
                Duration::from_millis(50),
                b"data: {\"type\":\"response.output_text.delta\",".to_vec(),
            ),
            (
                Duration::from_millis(300),
                b"\"delta\":\"b\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n"
                    .to_vec(),
            ),
        ];
        let mut sink = Sink(Vec::new());
        let error = match collect_sse_body(
            delayed_chunks(chunks),
            Duration::from_millis(200),
            Duration::from_secs(2),
            &mut sink,
            false,
        )
        .await
        {
            Ok(_) => panic!("partial chunks must not extend the SSE idle deadline"),
            Err(error) => error,
        };

        assert!(error.to_string().contains("without a complete SSE event"));
    }

    #[test]
    fn model_catalog_excludes_non_text_models() {
        assert!(is_responses_language_model(
            &json!({"completion_text_token_price": 0.00001}),
            "grok-4"
        ));
        assert!(is_responses_language_model(
            &json!({"output_modalities":["text"]}),
            "future-model"
        ));
        assert!(!is_responses_language_model(
            &json!({"output_modalities":["image"]}),
            "grok-imagine-image"
        ));
        assert!(!is_responses_language_model(
            &json!({"supports_responses":false,"output_modalities":["text"]}),
            "disabled-model"
        ));
        assert!(!is_responses_language_model(
            &json!({"image_price": 0.02}),
            "grok-imagine-image"
        ));
        assert!(!is_responses_language_model(&json!({}), "unknown-model"));
    }

    #[test]
    fn invalid_reasoning_recovery_is_narrow_and_one_shot_ready() {
        let payload = json!({
            "input": [
                {"type":"reasoning","encrypted_content":"stale","summary":[]},
                {"type":"message","role":"user","content":[]}
            ]
        });
        assert!(has_reasoning_replay(&payload));
        assert!(invalid_encrypted_content(
            StatusCode::BAD_REQUEST,
            r#"{"error":{"code":"invalid_encrypted_content","message":"could not verify"}}"#
        ));
        assert!(!invalid_encrypted_content(
            StatusCode::INTERNAL_SERVER_ERROR,
            "invalid_encrypted_content"
        ));

        let retry = without_reasoning_replay(&payload);
        assert!(!has_reasoning_replay(&retry));
        assert_eq!(retry["input"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn chat_output_keeps_connector_reasoning_state_private() {
        let output = chat_output(
            StreamResult {
                thinking: String::new(),
                content: "answer".to_string(),
                calls: Vec::new(),
                reasoning_items: vec![json!({
                    "type":"reasoning",
                    "id":"provider-item",
                    "encrypted_content":"secret"
                })],
                reset_reasoning_before: false,
                usage: None,
            },
            "thread",
        );
        let state = &output.assistant_msg[crate::protocol::XAI_REASONING_STATE_FIELD];
        assert_eq!(state["v"], 1);
        assert_eq!(state["scope"], "thread");
        assert_eq!(state["reset_before"], false);
        assert_eq!(state["items"][0]["encrypted_content"], "secret");
        assert!(state["items"][0].get("id").is_none());
    }

    #[test]
    fn recovery_output_persists_a_reset_boundary_without_new_reasoning() {
        let output = chat_output(
            StreamResult {
                thinking: String::new(),
                content: "answer".to_string(),
                calls: Vec::new(),
                reasoning_items: Vec::new(),
                reset_reasoning_before: true,
                usage: None,
            },
            "thread",
        );
        let state = &output.assistant_msg[crate::protocol::XAI_REASONING_STATE_FIELD];
        assert_eq!(state["reset_before"], true);
        assert_eq!(state["items"], json!([]));
    }

    #[test]
    fn usage_normalization_preserves_cached_tokens() {
        let stats = usage_stats(
            Some(&json!({
                "input_tokens": 10,
                "output_tokens": 4,
                "input_tokens_details": {"cached_tokens": 6}
            })),
            12.5,
        );
        assert_eq!(stats["prompt_eval_count"], 10);
        assert_eq!(stats["eval_count"], 4);
        assert_eq!(stats["cached_tokens"], 6);
        assert_eq!(stats["total_duration"], 12_500_000);
    }

    #[tokio::test]
    async fn truncated_responses_start_a_clean_attempt_after_a_gateway_error() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for (status, data) in [
                (503, ""),
                (
                    200,
                    "data: {\"type\":\"response.output_text.delta\",\"delta\":\"lost\"}\n\n",
                ),
                (
                    200,
                    "data: {\"type\":\"response.output_text.delta\",\"delta\":\"fresh\"}\n\n\
                    data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
                ),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let n = socket.read(&mut request).await.unwrap();
                assert!(request[..n].starts_with(b"POST /v1/responses "));
                socket.write_all(format!(
                    "HTTP/1.1 {status} Test\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nRetry-After: 0\r\nConnection: close\r\n\r\n{data}",
                    data.len()
                ).as_bytes()).await.unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("auth.json");
        std::fs::write(
            &path,
            r#"{"access_token":"fixture","refresh_token":"fixture"}"#,
        )
        .unwrap();
        let mut client = SuperGrokClient::new(Arc::new(SuperGrokConfig::new(&path))).unwrap();
        let mut config = SuperGrokConfig::new(&path);
        config.inference_base_url = format!("http://{address}/v1");
        client.config = Arc::new(config);
        let result = client
            .chat(&json!([{"role":"user","content":"Hi"}]), None, None, "gm")
            .await
            .unwrap();
        assert_eq!(result.content, "fresh");
        assert_eq!(client.call_log().len(), 1);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn transient_response_is_retried_before_streaming_starts() {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for response in [
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nRetry-After: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK",
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0u8; 1_024];
                let _ = socket.read(&mut request).await.unwrap();
                socket.write_all(response.as_bytes()).await.unwrap();
                socket.shutdown().await.unwrap();
            }
        });

        let directory = tempfile::tempdir().unwrap();
        let client = SuperGrokClient::new(Arc::new(SuperGrokConfig::new(
            directory.path().join("auth.json"),
        )))
        .unwrap();
        let url = format!("http://{address}/probe");
        let auth_epoch = client.oauth.begin_request().unwrap();
        let mut sink = gml_llm::NullSink;
        let mut attempt = ResponseAttempt::new("xai", &mut sink);
        let response = client
            .send_with_transient_retry(&mut attempt, auth_epoch, || client.http.get(&url))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn logout_stops_retries_before_another_bearer_request() {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1_024];
            let _ = socket.read(&mut request).await.unwrap();
            socket
                .write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nRetry-After: 1\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
            socket.shutdown().await.unwrap();
        });

        let directory = tempfile::tempdir().unwrap();
        let client = SuperGrokClient::new(Arc::new(SuperGrokConfig::new(
            directory.path().join("auth.json"),
        )))
        .unwrap();
        let url = format!("http://{address}/probe");
        let auth_epoch = client.oauth.begin_request().unwrap();
        let mut sink = gml_llm::NullSink;
        let mut attempt = ResponseAttempt::new("xai", &mut sink);
        let request =
            client.send_with_transient_retry(&mut attempt, auth_epoch, || client.http.get(&url));
        let logout = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            client.oauth.logout().await.unwrap();
        };
        let (result, ()) = tokio::join!(request, logout);

        assert!(result
            .unwrap_err()
            .to_string()
            .contains("authentication changed"));
        server.await.unwrap();
    }
}
