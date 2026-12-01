use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State};
use axum::response::Response;
use gml_persistence::{DialogStore, StoreError};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::{join_json, AppState, ImageServiceError};

const PAGE_SIZE: usize = 40;
static GENERATING: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_REQUESTS: LazyLock<Mutex<HashSet<(String, i64)>>> = LazyLock::new(Mutex::default);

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

pub(super) struct LoggedRequest {
    store: Arc<DialogStore>,
    id: i64,
    started: Instant,
}

pub(super) async fn begin(
    store: &Arc<DialogStore>,
    provider: &str,
    request: &Map<String, Value>,
    references: usize,
) -> Option<LoggedRequest> {
    let started = Instant::now();
    let text = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or_default();
    let number = |key: &str| request.get(key).and_then(Value::as_u64);
    let entry = json!({
        "at": now_ms(),
        "provider": provider,
        "model": text("model"),
        "width": number("width"),
        "height": number("height"),
        "references": references,
        "prompt": text("prompt"),
        "text_encoder": text("text_encoder"),
        "auto_prompt": request.get("auto_prompt").and_then(Value::as_bool).unwrap_or(false),
        "status": "sent",
    });
    let id = write(store, move |store| store.append_image_log_entry(&entry)).await?;
    ACTIVE_REQUESTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((store.db_path().to_owned(), id));
    Some(LoggedRequest {
        store: store.clone(),
        id,
        started,
    })
}

impl LoggedRequest {
    pub(super) async fn finish(self, result: &Result<Value, ImageServiceError>) {
        let mut outcome = match result {
            Ok(value) => {
                let urls: Vec<_> = value
                    .get("images")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|image| image.get("url").and_then(Value::as_str))
                    .collect();
                json!({ "status": "ok", "images": urls.len(), "image_urls": urls })
            }
            Err(error) => json!({
                "status": "error",
                "http_status": error.status.as_u16(),
                "error": error.message,
            }),
        };
        outcome["elapsed_ms"] = json!(self.started.elapsed().as_millis() as u64);
        let id = self.id;
        write(&self.store, move |store| {
            store.finish_image_log_entry(id, &outcome)
        })
        .await;
    }
}

impl Drop for LoggedRequest {
    fn drop(&mut self) {
        ACTIVE_REQUESTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(self.store.db_path().to_owned(), self.id));
    }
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
}

#[derive(Deserialize)]
pub(super) struct LogQuery {
    before: Option<i64>,
}

pub(super) async fn list(State(state): State<AppState>, Query(query): Query<LogQuery>) -> Response {
    join_json(
        tokio::task::spawn_blocking(move || {
            let mut entries = state.store.image_log_entries(query.before, PAGE_SIZE + 1)?;
            let next_before = if entries.len() > PAGE_SIZE {
                entries.pop();
                entries.last().and_then(|entry| entry["id"].as_i64())
            } else {
                None
            };
            let active = ACTIVE_REQUESTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for entry in &mut entries {
                if entry["status"] == "sent"
                    && entry["id"]
                        .as_i64()
                        .is_some_and(|id| active.contains(&(state.store.db_path().to_owned(), id)))
                {
                    entry["status"] = json!("running");
                }
            }
            drop(active);
            Ok(json!({
                "ok": true,
                "enabled": state.settings.image_debug_enabled(None),
                "entries": entries,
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
