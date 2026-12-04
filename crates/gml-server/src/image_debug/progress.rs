use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Instant;

use axum::http::StatusCode;
use axum::response::Response;
use gml_persistence::DialogStore;
use serde_json::{json, Map, Value};
use tokio::sync::watch;

use super::{now_ms, write, Generating};
use crate::{AppState, ImageServiceError, IMAGE_PROVIDER_LOCAL};

struct Progress {
    id: i64,
    provider_attempt: u32,
    started: Instant,
    stages: Vec<Value>,
    fields: Map<String, Value>,
}

type Shared = Arc<Mutex<Progress>>;
type Requests = HashMap<(String, i64), Shared>;
static ACTIVE: LazyLock<Mutex<Requests>> = LazyLock::new(Mutex::default);
static REVISION: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::channel(now_ms()).0);
tokio::task_local! { static CURRENT: Option<Shared>; }
tokio::task_local! { static PART: &'static str; }

pub(super) fn changed() {
    REVISION.send_modify(|rev| *rev = rev.wrapping_add(1));
}

pub(super) fn changes() -> watch::Receiver<u64> {
    REVISION.subscribe()
}

pub(crate) fn enabled() -> bool {
    CURRENT.try_with(Option::is_some).unwrap_or(false) || crate::bestiary::activity::enabled()
}

pub(super) fn next_provider_attempt() -> Option<(i64, u32)> {
    CURRENT
        .try_with(|current| {
            let mut progress = current
                .as_ref()?
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            progress.provider_attempt += 1;
            Some((progress.id, progress.provider_attempt))
        })
        .ok()
        .flatten()
}

fn update(f: impl FnOnce(&mut Progress)) {
    let _ = CURRENT.try_with(|current| {
        if let Some(current) = current {
            f(&mut current.lock().unwrap_or_else(PoisonError::into_inner));
            changed();
        }
    });
}

pub(crate) fn stage(name: &str) {
    step(name, None);
}

pub(crate) fn rejection(reason: &str) {
    crate::bestiary::activity::report(
        || json!({"stage":"prompt_revision","reason":reason.chars().take(500).collect::<String>()}),
    );
    update(|p| {
        if let Some(stage) = p.stages.last_mut() {
            stage["reason"] = json!(reason.chars().take(240).collect::<String>());
        }
    });
}

pub(crate) fn model_input(messages: &[Value]) {
    update(|p| {
        if let Some(stage) = p.stages.last_mut() {
            let chars: usize = messages
                .iter()
                .filter_map(|m| m["content"].as_str())
                .map(|s| s.chars().count())
                .sum();
            stage["input_chars"] = json!(chars);
        }
    });
}

pub(crate) fn step(name: &str, attempt: Option<usize>) {
    crate::bestiary::activity::report(
        || json!({"stage":"image_step","step":name,"attempt":attempt,"part":PART.try_with(|part| *part).ok()}),
    );
    update(|p| {
        let part = PART.try_with(|part| *part).ok();
        if p.stages.last().is_some_and(|s| {
            s["name"] == name
                && s["part"].as_str() == part
                && s["attempt"].as_u64() == attempt.map(|n| n as u64)
        }) {
            return;
        }
        let mut stage = json!({"name": name, "offset_ms": p.started.elapsed().as_millis() as u64});
        if let Some(part) = part {
            stage["part"] = json!(part);
        }
        if let Some(attempt) = attempt {
            stage["attempt"] = json!(attempt);
        }
        p.stages.push(stage);
    });
}

pub(crate) async fn part<T>(name: &'static str, work: impl Future<Output = T>) -> T {
    PART.scope(name, work).await
}

pub(crate) fn fields(f: impl FnOnce(&mut Map<String, Value>)) {
    update(|p| f(&mut p.fields));
}

pub(crate) fn sent(provider: &str, data: &Map<String, Value>, references: usize) {
    fields(|fields| {
        fields.insert("provider".into(), json!(provider));
        fields.insert("references".into(), json!(references));
        for key in [
            "prompt",
            "model",
            "text_encoder",
            "vae",
            "family",
            "comfy_port",
            "megapixels",
            "lora",
            "lora_strength",
            "lora_trigger",
            "downscale_to_requested",
            "steps",
            "width",
            "height",
        ] {
            if let Some(value) = data.get(key) {
                fields.insert(key.into(), value.clone());
            }
        }
    });
}

pub(crate) fn rendered(value: &Value) {
    fields(|fields| {
        for key in [
            "model",
            "text_encoder",
            "vae",
            "family",
            "workflow",
            "steps",
            "width",
            "height",
            "comfy_execution_ms",
        ] {
            if let Some(v) = value.get(key).filter(|v| !v.is_null()) {
                fields.insert(key.into(), v.clone());
            }
        }
        let urls = fields
            .entry("image_urls")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap();
        urls.extend(
            value["images"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|image| image.get("url").cloned()),
        );
        let count = urls.len();
        fields.insert("images".into(), json!(count));
    });
}

impl Progress {
    fn snapshot(&self) -> Map<String, Value> {
        let mut fields = self.fields.clone();
        fields.insert(
            "elapsed_ms".into(),
            json!(self.started.elapsed().as_millis() as u64),
        );
        fields.insert("stages".into(), json!(self.stages));
        fields
    }
}

pub(super) fn overlay(store: &str, entries: &mut [Value]) {
    let active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    for entry in entries {
        if entry["status"] != "sent" {
            continue;
        }
        if let Some(progress) = entry["id"]
            .as_i64()
            .and_then(|id| active.get(&(store.to_owned(), id)))
        {
            entry.as_object_mut().unwrap().extend(
                progress
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .snapshot(),
            );
            entry["status"] = json!("running");
        }
    }
}

struct Request {
    store: Arc<DialogStore>,
    id: i64,
    progress: Shared,
    finished: bool,
}

impl Request {
    async fn begin(state: &AppState, source: &str, subject: &str) -> Option<Self> {
        let settings = state.settings.get();
        if !state.settings.image_debug_enabled(Some(&settings)) {
            return None;
        }
        let started = Instant::now();
        let stages = vec![json!({"name":"context","offset_ms":0})];
        let entry = json!({"status":"sent","at":now_ms(),"source":source.chars().take(64).collect::<String>(),
            "subject":subject.chars().take(200).collect::<String>(),
            "provider":state.settings.image_provider(Some(&settings)),"stages":stages});
        let id = write(&state.store, move |store| {
            store.append_image_log_entry(&entry)
        })
        .await?;
        let progress = Arc::new(Mutex::new(Progress {
            id,
            provider_attempt: 0,
            started,
            stages,
            fields: Map::new(),
        }));
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((state.store.db_path().to_owned(), id), progress.clone());
        changed();
        Some(Self {
            store: state.store.clone(),
            id,
            progress,
            finished: false,
        })
    }

    async fn finish(&mut self, error: Option<(StatusCode, String)>) {
        let mut outcome = self
            .progress
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .snapshot();
        match error {
            Some((code, message)) => {
                outcome.insert("status".into(), json!("error"));
                outcome.insert("http_status".into(), json!(code.as_u16()));
                outcome.entry("error").or_insert(json!(message));
            }
            None => {
                outcome.insert("status".into(), json!("ok"));
            }
        }
        let id = self.id;
        write(&self.store, move |store| {
            store.finish_image_log_entry(id, &Value::Object(outcome))
        })
        .await;
        self.finished = true;
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(self.store.db_path().to_owned(), self.id));
        if !self.finished {
            let mut outcome = self
                .progress
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .snapshot();
            outcome.insert("status".into(), json!("interrupted"));
            let (store, id) = (self.store.clone(), self.id);
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    write(&store, move |store| {
                        store.finish_image_log_entry(id, &Value::Object(outcome))
                    })
                    .await;
                    changed();
                });
            }
        }
        changed();
    }
}

async fn run<T>(
    state: &AppState,
    source: &str,
    subject: &str,
    work: impl Future<Output = T>,
    failure: impl FnOnce(&T) -> Option<(StatusCode, String)>,
) -> T {
    if CURRENT.try_with(|_| ()).is_ok() {
        return work.await;
    }
    let _counter =
        (state.settings.image_provider(None) == IMAGE_PROVIDER_LOCAL).then(Generating::start);
    let mut request = Request::begin(state, source, subject).await;
    let result = CURRENT
        .scope(request.as_ref().map(|r| r.progress.clone()), work)
        .await;
    if let Some(request) = &mut request {
        request.finish(failure(&result)).await;
    }
    result
}

pub(crate) async fn track<T>(
    state: &AppState,
    source: &str,
    subject: &str,
    work: impl Future<Output = Result<T, ImageServiceError>>,
) -> Result<T, ImageServiceError> {
    run(state, source, subject, work, |r| {
        r.as_ref().err().map(|e| (e.status, e.message.clone()))
    })
    .await
}

pub(crate) async fn track_http(
    state: &AppState,
    source: &str,
    subject: &str,
    work: impl Future<Output = Response>,
) -> Response {
    run(state, source, subject, work, |r| {
        let status = r.status();
        (!status.is_success()).then(|| (status, status.to_string()))
    })
    .await
}
