//! What the image generation is doing right now, for the status chip and for
//! the optional debug log: the prompt that went out and whether a result came
//! back.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const KEPT_ENTRIES: usize = 40;

static GENERATING: AtomicUsize = AtomicUsize::new(0);
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
static LOG: LazyLock<Mutex<VecDeque<Value>>> = LazyLock::new(Mutex::default);

/// Counts one local generation while it lives.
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

/// Local generations running right now.
pub(crate) fn generating() -> usize {
    GENERATING.load(Ordering::SeqCst)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// Record a request that is about to be sent. Returns the entry id.
pub(crate) fn begin(
    provider: &str,
    request: &serde_json::Map<String, Value>,
    references: usize,
) -> usize {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let text = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or_default();
    let number = |key: &str| request.get(key).and_then(Value::as_u64);
    let entry = json!({
        "id": id,
        "at": now_ms(),
        "provider": provider,
        "model": text("model"),
        "width": number("width"),
        "height": number("height"),
        "references": references,
        "prompt": text("prompt"),
        "text_encoder": text("text_encoder"),
        "auto_prompt": request.get("auto_prompt").and_then(Value::as_bool).unwrap_or(false),
        "status": "running",
    });
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    log.push_back(entry);
    while log.len() > KEPT_ENTRIES {
        log.pop_front();
    }
    id
}

/// Record how the request ended: `Ok(images)` or `Err((http status, message))`.
pub(crate) fn finish(id: usize, outcome: Result<Vec<String>, (u16, &str)>) {
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(entry) = log
        .iter_mut()
        .find(|entry| entry.get("id").and_then(Value::as_u64) == Some(id as u64))
    else {
        return;
    };
    let started = entry.get("at").and_then(Value::as_u64).unwrap_or(0);
    entry["elapsed_ms"] = json!(now_ms().saturating_sub(started));
    match outcome {
        Ok(urls) => {
            entry["status"] = json!("ok");
            entry["images"] = json!(urls.len());
            entry["image_urls"] = json!(urls);
        }
        Err((status, message)) => {
            entry["status"] = json!("error");
            entry["http_status"] = json!(status);
            entry["error"] = json!(message);
        }
    }
}

/// A rating the self-check gave to a picture, shown in the log beside the
/// request that made it.
pub(crate) fn record_check(score: f64, problems: &[String], prompt: &str) {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    log.push_back(json!({
        "id": id,
        "at": now_ms(),
        "status": "check",
        "score": score,
        "problems": problems,
        "prompt": prompt,
    }));
    while log.len() > KEPT_ENTRIES {
        log.pop_front();
    }
}

/// Newest first.
pub(crate) fn entries() -> Vec<Value> {
    LOG.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .rev()
        .cloned()
        .collect()
}

pub(crate) fn clear() {
    LOG.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_records_the_prompt_and_how_the_request_ended() {
        let request = json!({"prompt": "a quiet tavern", "width": 768, "model": "m"});
        let id = begin("local", request.as_object().unwrap(), 1);
        let running = entries()
            .into_iter()
            .find(|e| e["id"] == json!(id))
            .unwrap();
        assert_eq!(running["status"], "running");
        assert_eq!(running["prompt"], "a quiet tavern");
        assert_eq!(running["references"], 1);

        finish(id, Err((503, "sidecar down")));
        let failed = entries()
            .into_iter()
            .find(|e| e["id"] == json!(id))
            .unwrap();
        assert_eq!(failed["status"], "error");
        assert_eq!(failed["http_status"], 503);
        assert_eq!(failed["error"], "sidecar down");

        let id = begin("local", request.as_object().unwrap(), 0);
        finish(id, Ok(vec!["/image-files/run/a.png".to_string()]));
        let done = entries()
            .into_iter()
            .find(|e| e["id"] == json!(id))
            .unwrap();
        assert_eq!(done["status"], "ok");
        assert_eq!(done["images"], 1);
        assert_eq!(done["image_urls"][0], "/image-files/run/a.png");
    }

    #[test]
    fn the_counter_follows_the_guard() {
        let before = generating();
        let guard = Generating::start();
        assert_eq!(generating(), before + 1);
        drop(guard);
        assert_eq!(generating(), before);
    }
}
