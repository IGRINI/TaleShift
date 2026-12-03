use crate::{
    architect_feed_response, architect_state_value, json_response, ok_json, AppState,
    ArchitectFeed, ArchitectStateParts, AxPath, ModelBinding, Response, State, StatusCode,
};
use gml_llm::Backend;
use gml_orchestrator::ClientFactory;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{future::Future, sync::Arc};
use tokio::sync::{mpsc, OwnedMutexGuard};
use uuid::Uuid;

pub(super) async fn validate_package_sites(
    app: &AppState,
    world_id: Option<&str>,
    before: &Value,
    candidate: &Value,
) -> Result<(), String> {
    let ids = gml_agents::architect_map::new_references(before, candidate)?;
    if ids.is_empty() {
        return Ok(());
    }
    let world_id = world_id.ok_or("A saved world map is required to add an atlas place_id to this draft")?.to_owned();
    let store = app.world_store.clone();
    let atlas = tokio::task::spawn_blocking(move || store.world_atlas(&world_id))
        .await.map_err(|why| why.to_string())?.map_err(|why| why.to_string())?;
    if let Some(id) = ids.iter().find(|id| atlas.map.site(id).is_none()) {
        return Err(format!("Unknown atlas place_id {id}. Choose a place on the bound world map or create it there first."));
    }
    Ok(())
}

pub(super) async fn validate_story_sites(
    app: &AppState,
    world_id: Option<&str>,
    story_id: Option<&str>,
    patch: &Value,
) -> Result<(), String> {
    let Some(fields) = patch.as_object() else { return Ok(()) };
    if !["atlas_start_site_id", "scene", "player_character", "player", "npcs"].iter().any(|key| fields.contains_key(*key)) {
        return Ok(());
    }
    let Some(id) = story_id else {
        return validate_package_sites(app, world_id, &Value::Null, patch).await;
    };
    let row = app.story_store.lock().expect("story store lock poisoned")
        .draft_row(id).map_err(|why| why.to_string())?;
    let before = &row["seed"];
    let mut next = before.as_object().cloned().unwrap_or_default();
    next.extend(fields.clone());
    next.retain(|_, value| !value.is_null());
    let world_id = row["world_ref"]["id"].as_str();
    validate_package_sites(app, world_id, before, &Value::Object(next)).await
}

pub(super) async fn validate_character_sites(
    app: &AppState,
    world_id: Option<&str>,
    character_id: Option<&str>,
    draft: &Value,
) -> Result<(), String> {
    if draft.get("origin_site_id").is_none_or(Value::is_null) {
        return Ok(());
    }
    let stored = character_id.and_then(|id| crate::package_rules::character(app, id));
    let before = stored.as_ref().and_then(|row| row.pointer("/payload/player_character")).unwrap_or(&Value::Null);
    let world_id = stored.as_ref().and_then(|row| row.pointer("/world_ref/id")).and_then(Value::as_str).or(world_id);
    validate_package_sites(app, world_id, before, draft).await
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct ArchitectBinding {
    #[serde(flatten)]
    pub model: ModelBinding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

impl From<ModelBinding> for ArchitectBinding {
    fn from(model: ModelBinding) -> Self {
        Self {
            model,
            reasoning_effort: None,
        }
    }
}

impl ArchitectBinding {
    pub fn clients(
        &self,
        app: &AppState,
    ) -> Result<(Arc<dyn Backend>, ClientFactory), gml_persistence::StoreError> {
        let (client, child, _) = app.store.clients_for_binding(&self.model)?;
        let effort = self
            .reasoning_effort
            .as_deref()
            .unwrap_or("default")
            .to_owned();
        client.set_reasoning_effort(&effort);
        Ok((
            client,
            Arc::new(move || {
                let client = child();
                client.set_reasoning_effort(&effort);
                client
            }),
        ))
    }
}

pub(super) fn resolve_effort(
    requested: Option<&Value>,
    previous: Option<&ArchitectBinding>,
    supported: Option<&[String]>,
) -> Result<Option<String>, String> {
    let accepts = |level: &str| {
        level == "default"
            || match supported {
                Some(levels) => levels.iter().any(|item| item == level),
                None => gml_config::REASONING_EFFORTS.contains(&level),
            }
    };
    if let Some(requested) = requested {
        let level = requested
            .as_str()
            .ok_or("reasoning_effort must be a string")?;
        if !accepts(level) {
            return Err(format!(
                "unsupported reasoning effort for this model: {level}"
            ));
        }
        return Ok(Some(level.to_owned()));
    }
    Ok(previous
        .and_then(|b| b.reasoning_effort.clone())
        .filter(|level| accepts(level)))
}

#[derive(Eq, Hash, PartialEq)]
pub(super) enum Target {
    Package(&'static str, String),
    Request(Uuid),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Phase {
    Generating,
    Cancelled,
    Saving,
}

pub(super) struct Turn {
    pub id: Uuid,
    kind: &'static str,
    feed: Arc<ArchitectFeed>,
}

impl Turn {
    pub fn start(
        state: &AppState,
        kind: &'static str,
    ) -> (Self, mpsc::UnboundedSender<Value>, Response) {
        let feed = Arc::new(ArchitectFeed::new());
        let id = Uuid::new_v4();
        state
            .architect_registry
            .register(Target::Request(id), &feed);
        feed.publish(json!({"kind":"architect_started","request_id":id.to_string()}));
        let (tx, rx) = mpsc::unbounded_channel();
        let response = architect_feed_response(feed.clone(), kind, rx);
        (Self { id, kind, feed }, tx, response)
    }

    pub fn bind(&self, state: &AppState, id: &str) {
        state
            .architect_registry
            .register(Target::Package(self.kind, id.into()), &self.feed);
    }

    async fn interruptible<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let mut phase = self.feed.phase.subscribe();
        tokio::select! {
            biased;
            _ = phase.wait_for(|p| *p == Phase::Cancelled) => None,
            result = work => Some(result),
        }
    }

    pub async fn lock(
        &self,
        state: &AppState,
        id: Option<&str>,
        message: &str,
        tx: &mpsc::UnboundedSender<Value>,
    ) -> Result<Option<OwnedMutexGuard<()>>, ()> {
        let Some(id) = id else { return Ok(None) };
        let lock = state.architect_lock(self.kind, id);
        self.interruptible(lock.lock_owned())
            .await
            .map(Some)
            .ok_or_else(|| {
                let _ = tx.send(json!({"kind":"architect_cancelled","message":message}));
            })
    }

    pub async fn generate<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let result = self.interruptible(work).await?;
        if self.feed.phase.send_if_modified(|phase| {
            if *phase != Phase::Generating {
                return false;
            }
            *phase = Phase::Saving;
            true
        }) {
            self.feed.publish(json!({"kind":"architect_saving"}));
            Some(result)
        } else {
            None
        }
    }

    pub async fn cancelled(
        &self,
        state: &AppState,
        id: &str,
        stored: ArchitectStateParts,
        binding: &ArchitectBinding,
        message: &str,
        mut event: Value,
    ) -> Value {
        let (cache_session_id, cache_thread_id) = crate::architect_cache_ids(&stored, &binding.model);
        event["model_binding"] = json!(binding);
        event["messages"] = json!(stored.messages);
        event["message"] = json!(message);
        let previous = architect_state_value(
            stored.messages,
            stored.model_history,
            cache_session_id.as_deref(),
            cache_thread_id.as_deref(),
            binding,
        );
        let db = state.store.clone();
        let id = id.to_owned();
        let kind = self.kind;
        match tokio::task::spawn_blocking(move || db.set_architect_chat(kind, &id, &previous))
            .await
            .map_err(|e| e.to_string())
            .and_then(|result| result.map_err(|e| e.to_string()))
        {
            Ok(()) => event["kind"] = json!("architect_cancelled"),
            Err(error) => {
                event["kind"] = json!("architect_error");
                event["code"] = json!("architect_history_save_failed");
                event["reason"] = json!(error);
            }
        }
        event
    }
}

pub(super) async fn cancel(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let feed = Uuid::parse_str(&id)
        .ok()
        .and_then(|id| state.architect_registry.get(Target::Request(id)));
    let Some(feed) = feed.filter(|feed| !feed.is_finished()) else {
        return json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok":false,"code":"architect_not_running"}),
        );
    };
    feed.phase.send_if_modified(|phase| {
        if *phase != Phase::Generating {
            return false;
        }
        *phase = Phase::Cancelled;
        true
    });
    let status = if *feed.phase.borrow() == Phase::Cancelled {
        "cancelling"
    } else {
        "saving"
    };
    ok_json(&json!({"ok":true,"status":status}))
}

pub(super) async fn character_result(
    State(state): State<AppState>,
    AxPath((id, request_id)): AxPath<(String, String)>,
) -> Response {
    let guard = state.architect_lock("character", &id).lock_owned().await;
    let result = tokio::task::spawn_blocking(move || -> Result<Option<Value>, String> {
        let _guard = guard;
        let chat = state.store.get_architect_chat("character", &id)
            .map_err(|e| e.to_string())?;
        if chat.as_ref().and_then(|v| v["completed_request_id"].as_str()) != Some(&request_id) {
            return Ok(None);
        }
        let (messages, binding) = crate::architect_public_state(chat, state.store.default_binding())?;
        let mut character = state.character_store.lock().expect("character store lock poisoned")
            .get_character(&id).map_err(|e| e.to_string())?;
        crate::rewrite_character_asset_url(&mut character);
        Ok(Some(json!({
            "ok": true, "character_id": id, "request_id": request_id,
            "character": character, "messages": messages, "model_binding": binding,
        })))
    }).await.map_err(|error| error.to_string()).and_then(|result| result);
    match result {
        Ok(Some(data)) => ok_json(&data),
        Ok(None) => json_response(
            StatusCode::CONFLICT,
            &json!({"ok":false,"code":"architect_stream_interrupted"}),
        ),
        Err(error) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok":false,"error":error}),
        ),
    }
}

pub(super) async fn save_error(response: Response, code: &str, mut event: Value) -> Value {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 65536).await;
    let body = bytes
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let reason = body
        .as_ref()
        .and_then(|body| body["error"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("HTTP {status}"));
    tracing::warn!(code, %status, %reason, "architect request failed");
    event["kind"] = json!("architect_error");
    event["code"] = json!(code);
    event["status"] = json!(status.as_u16());
    event["data"] = json!(reason);
    event["reason"] = json!(reason);
    event
}
