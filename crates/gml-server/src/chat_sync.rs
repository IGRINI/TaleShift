use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue};
use axum::response::Response;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::time::{timeout_at, Instant};

use crate::{
    active_turn_value, chat_scope_id, committed_turn_for_request, ok_json, payload,
    resolve_owned_turn_chat, sys_tokens, visuals, with_cached_chat, AppState, Config,
    DialogRuntime, RuntimeSettings,
};

#[derive(Deserialize)]
pub(super) struct Changes {
    since: Option<String>,
}

pub(super) fn session(rt: &mut DialogRuntime, cfg: &Config, settings: &RuntimeSettings) -> Value {
    let mut result = json!({"ok": true, "chat_id": rt.chat_id});
    result["chat"] = payload::chat_response(rt, true);
    result["state"] = payload::state(rt, cfg, settings);
    result["transcript"] = json!({"events": payload::replay_events(rt)});
    result
}

pub(super) async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(changes): Query<Changes>,
) -> Result<Response, Response> {
    let scope = chat_scope_id();
    let id = resolve_owned_turn_chat(&state, &scope, Some(id)).await?;
    let deadline = Instant::now() + Duration::from_secs(20);
    if changes.since.is_none() {
        sys_tokens::ensure(&state.http);
    }
    let value = loop {
        let changed = state.turn_registry.changed.notified();
        let since = changes.since.clone();
        let active = state
            .turn_registry
            .active_for_chat(&scope, &id)
            .filter(|(_, turn)| since.is_none() || turn.history.is_none());
        let cfg = state.config.clone();
        let settings = state.settings.clone();
        let update = with_cached_chat(&state, id.clone(), move |rt| {
            let refresh = since.is_none_or(|known| known != payload::chat_revision(rt));
            let live = active.filter(|(request, _)| {
                committed_turn_for_request(&rt.transcript, request).is_none()
            });
            if !refresh && live.is_none() {
                return None;
            }
            let mut value = if refresh {
                session(rt, &cfg, &settings)
            } else {
                json!({"ok": true, "chat_id": rt.chat_id})
            };
            if let Some((request, turn)) = live {
                value["turn"] = active_turn_value(&rt.chat_id, &request, &turn);
            }
            Some(value)
        })
        .await?;
        if let Some(update) = update {
            if update.pointer("/state/visuals/pending") == Some(&Value::Bool(true)) {
                visuals::deferred::schedule(&state, &id);
            }
            break update;
        }
        if timeout_at(deadline, changed).await.is_err() {
            break json!({"ok": true, "chat_id": id});
        }
    };
    let mut response = ok_json(&value);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}
