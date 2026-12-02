use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State};
use axum::response::Response;
use gml_persistence::{DialogStore, StoreError};
use serde::Deserialize;
use serde_json::json;

use crate::{join_json, AppState};

pub(crate) mod inputs;
mod progress;
mod sidecar;
pub(crate) use progress::{
    enabled, fields, model_input, part, rejection, rendered, sent, stage, step, track, track_http,
};
pub(crate) use sidecar::sidecar_response;

const PAGE_SIZE: usize = 40;
static GENERATING: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct Generating;

impl Generating {
    pub(crate) fn start() -> Self {
        GENERATING.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for Generating {
    fn drop(&mut self) {
        GENERATING.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) fn generating() -> usize {
    GENERATING.load(Ordering::SeqCst)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

async fn write<T: Send + 'static>(
    store: &Arc<DialogStore>,
    operation: impl FnOnce(&DialogStore) -> Result<T, StoreError> + Send + 'static,
) -> Option<T> {
    let store = store.clone();
    match tokio::task::spawn_blocking(move || operation(&store)).await {
        Ok(Ok(value)) => return Some(value),
        Ok(Err(error)) => tracing::warn!("image request log write failed: {error}"),
        Err(error) => tracing::warn!("image request log task failed: {error}"),
    }
    None
}

pub(super) async fn record_check(
    store: &Arc<DialogStore>,
    score: f64,
    problems: &[String],
    prompt: &str,
) {
    let entry = json!({
        "at": now_ms(),
        "status": "check",
        "score": score,
        "problems": problems,
        "prompt": prompt,
    });
    write(store, move |store| store.append_image_log_entry(&entry)).await;
    progress::changed();
}

#[derive(Deserialize)]
pub(super) struct LogQuery {
    before: Option<i64>,
    revision: Option<u64>,
}

pub(super) async fn list(State(state): State<AppState>, Query(query): Query<LogQuery>) -> Response {
    let mut changes = progress::changes();
    let seen = *changes.borrow_and_update();
    if query.revision == Some(seen) {
        let _ = tokio::time::timeout(Duration::from_secs(20), changes.changed()).await;
    }
    let revision = *changes.borrow_and_update();
    join_json(
        tokio::task::spawn_blocking(move || {
            let mut entries = state.store.image_log_entries(query.before, PAGE_SIZE + 1)?;
            let next_before = if entries.len() > PAGE_SIZE {
                entries.pop();
                entries.last().and_then(|entry| entry["id"].as_i64())
            } else {
                None
            };
            progress::overlay(state.store.db_path(), &mut entries);
            Ok(json!({
                "ok": true,
                "enabled": state.settings.image_debug_enabled(None),
                "entries": entries,
                "revision": revision,
                "next_before": next_before,
            }))
        })
        .await,
    )
}

pub(super) async fn clear(State(state): State<AppState>) -> Response {
    join_json(
        tokio::task::spawn_blocking(move || {
            state.store.clear_image_log()?;
            progress::changed();
            Ok(json!({ "ok": true }))
        })
        .await,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counter_follows_the_guard() {
        let before = generating();
        let guard = Generating::start();
        assert_eq!(generating(), before + 1);
        drop(guard);
        assert_eq!(generating(), before);
    }
}
