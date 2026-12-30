use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use gml_orchestrator::{turn::romance::debug::Observer, Session};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::{chat_scope_id, join_json, json_response, resolve_owned_turn_chat, AppState};

const PAGE_SIZE: usize = 20;
static REVISION: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::channel(now()).0);
static BOOT: LazyLock<u64> = LazyLock::new(now);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(super) fn changed() {
    REVISION.send_modify(|value| *value = value.wrapping_add(1));
}

#[derive(Default)]
pub(super) struct Recorder(Option<(Observer, JoinHandle<()>)>);

impl Recorder {
    pub(super) fn start(
        state: &AppState,
        session: &mut Session,
        guest: &str,
        chat: &str,
        turn: i64,
        request_id: &str,
    ) -> Self {
        if !state.settings.romance_debug_enabled()
            || (session.romance_client.is_none() && session.romance_scene.is_none())
        {
            return Self::default();
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<(Value, Value)>();
        session.romance_debug = Some(tx.clone());
        let store = state.store.clone();
        let (guest, chat) = (guest.to_owned(), chat.to_owned());
        let mut head = json!({"turn":turn, "status":"running","boot":*BOOT});
        let mut detail = json!({"request_id":request_id});
        let task = tokio::spawn(async move {
            let mut id = None;
            let mut version = 0;
            let mut started = None;
            loop {
                let (patch, data) = rx
                    .recv()
                    .await
                    .unwrap_or_else(|| (json!({"status":"interrupted"}), json!({})));
                if patch.get("status").is_some() && started.is_none() {
                    break;
                }
                let start = started.get_or_insert_with(|| {
                    head["at"] = json!(now());
                    Instant::now()
                });
                merge(&mut head, patch);
                merge(&mut detail, data);
                while let Ok((patch, data)) = rx.try_recv() {
                    merge(&mut head, patch);
                    merge(&mut detail, data);
                }
                let finished = head["status"] != "running";
                version += 1;
                head["version"] = json!(version);
                head["elapsed_ms"] = json!(start.elapsed().as_millis() as u64);
                let db = store.clone();
                let (owner, key) = (guest.clone(), chat.clone());
                let (summary, body) = (head.clone(), detail.clone());
                let saved = tokio::task::spawn_blocking(move || {
                    db.write_romance_log(&owner, &key, id, &summary, &body)
                })
                .await;
                let Ok(Ok(row)) = saved else {
                    tracing::warn!("could not write private scene debug entry");
                    break;
                };
                id = row;
                if id.is_some() {
                    changed();
                }
                if finished {
                    break;
                }
            }
        });
        Self(Some((tx, task)))
    }

    pub(super) async fn finish(self, status: &str) {
        if let Some((tx, task)) = self.0 {
            let _ = tx.send((json!({"status":status}), json!({})));
            let _ = task.await;
        }
    }
}

fn merge(target: &mut Value, patch: Value) {
    if let (Some(target), Value::Object(fields)) = (target.as_object_mut(), patch) {
        target.extend(fields);
    }
}

#[derive(Deserialize)]
pub(super) struct LogQuery {
    chat_id: String,
    before: Option<i64>,
    revision: Option<u64>,
}

fn private(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

pub(super) async fn list(
    State(state): State<AppState>,
    Query(query): Query<LogQuery>,
) -> Result<Response, Response> {
    let scope = chat_scope_id();
    let chat = resolve_owned_turn_chat(&state, &scope, Some(query.chat_id)).await?;
    let mut changes = REVISION.subscribe();
    let seen = *changes.borrow_and_update();
    if query.revision == Some(seen) {
        let _ = tokio::time::timeout(Duration::from_secs(20), changes.changed()).await;
    }
    let revision = *changes.borrow_and_update();
    Ok(private(join_json(
        tokio::task::spawn_blocking(move || {
            let mut entries =
                state
                    .store
                    .romance_log_page(&scope, &chat, query.before, PAGE_SIZE + 1)?;
            let next_before = if entries.len() > PAGE_SIZE {
                entries.pop();
                entries.last().and_then(|e| e["id"].as_i64())
            } else {
                None
            };
            for entry in &mut entries {
                let boot = entry.as_object_mut().and_then(|e| e.remove("boot"));
                if entry["status"] == "running"
                    && boot.as_ref().and_then(Value::as_u64) != Some(*BOOT)
                {
                    entry["status"] = json!("interrupted");
                }
            }
            Ok(json!({
                "ok": true,
                "entries": entries,
                "revision": revision,
                "next_before": next_before,
                "enabled": state.settings.romance_debug_enabled()
            }))
        })
        .await,
    )))
}

pub(super) async fn detail(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<LogQuery>,
) -> Result<Response, Response> {
    let scope = chat_scope_id();
    let chat = resolve_owned_turn_chat(&state, &scope, Some(query.chat_id)).await?;
    let result =
        tokio::task::spawn_blocking(move || state.store.romance_log_detail(&scope, &chat, id))
            .await;
    Ok(private(match result {
        Ok(Ok(None)) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok":false,"error":"Entry not found"}),
        ),
        other => join_json(other.map(|r| r.map(|entry| json!({"ok":true,"entry":entry})))),
    }))
}

pub(super) async fn clear(
    State(state): State<AppState>,
    Query(query): Query<LogQuery>,
) -> Result<Response, Response> {
    let scope = chat_scope_id();
    let chat = resolve_owned_turn_chat(&state, &scope, Some(query.chat_id)).await?;
    Ok(private(join_json(
        tokio::task::spawn_blocking(move || {
            state.store.clear_romance_log(&scope, &chat)?;
            changed();
            Ok(json!({"ok":true}))
        })
        .await,
    )))
}
