use crate::{architect_feed_response, json_response, ok_json, ArchitectFeed};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

#[derive(Default)]
pub struct BestiaryGenerations {
    active: Mutex<HashMap<Uuid, watch::Sender<bool>>>,
}

impl BestiaryGenerations {
    pub(super) fn begin(self: &Arc<Self>) -> Generation {
        let id = Uuid::new_v4();
        let (stop, cancelled) = watch::channel(false);
        self.active.lock().unwrap().insert(id, stop);
        Generation {
            id,
            cancelled,
            registry: self.clone(),
        }
    }

    pub(super) fn cancel(&self, id: Uuid) -> bool {
        self.active
            .lock()
            .unwrap()
            .get(&id)
            .is_some_and(|stop| stop.send(true).is_ok())
    }

    pub(super) fn claim_commit(&self, id: Uuid) -> bool {
        self.active
            .lock()
            .unwrap()
            .remove(&id)
            .is_some_and(|stop| !*stop.borrow())
    }
}

pub(super) struct Generation {
    pub id: Uuid,
    pub(super) cancelled: watch::Receiver<bool>,
    registry: Arc<BestiaryGenerations>,
}

impl Generation {
    pub fn stopped(&self) -> bool {
        *self.cancelled.borrow()
    }

    pub async fn until_cancelled<T>(&mut self, work: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            biased;
            Ok(_) = self.cancelled.wait_for(|stop| *stop) => None,
            value = work => Some(value),
        }
    }
}

impl Drop for Generation {
    fn drop(&mut self) {
        self.registry.active.lock().unwrap().remove(&self.id);
    }
}

tokio::task_local! { static EVENTS: mpsc::UnboundedSender<Value>; }

pub(crate) fn requested(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|accept| {
            accept
                .split(',')
                .any(|item| item.trim() == "text/event-stream")
        })
}

pub(crate) fn enabled() -> bool {
    EVENTS.try_with(|_| ()).is_ok()
}

pub(crate) fn report(event: impl FnOnce() -> Value) {
    let _ = EVENTS.try_with(|tx| tx.send(json!({"kind":"progress","data":event()})));
}

pub(crate) async fn respond(
    stream: bool,
    work: impl Future<Output = Result<Value, (StatusCode, Value)>> + Send + 'static,
) -> Response {
    if !stream {
        return match work.await {
            Ok(data) => ok_json(&data),
            Err((status, data)) => json_response(status, &data),
        };
    }
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let frame = match EVENTS.scope(tx.clone(), work).await {
            Ok(data) => json!({"kind":"result","data":data}),
            Err((status, mut data)) => {
                data["status"] = json!(status.as_u16());
                json!({"kind":"error","data":data})
            }
        };
        let _ = tx.send(frame);
    });
    architect_feed_response(Arc::new(ArchitectFeed::new()), "bestiary", rx)
}
