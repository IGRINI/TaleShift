//! Portraits drawn again in the background.
//!
//! When how a character looks changes, their portrait no longer shows them (see
//! [`super::dialog`]). Drawing it again takes seconds to minutes, so it happens
//! after the turn has been committed: the story never waits for it, and each
//! result is merged into the saved chat under its lock as soon as it exists. The
//! interface polls the state while [`is_busy`] says work is pending.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use futures::future::join_all;
use gml_persistence::DialogRuntime;

use super::super::{
    dialog_visual_asset, image_generation_enabled, with_chat, with_chat_saved, AppState,
    ImageServiceError, IMAGE_PROVIDER_LOCAL,
};
use super::dialog::{draw, merge_redraw, redraw_candidates, Candidate};
use super::references::chat_client;

/// A character whose portrait could not be drawn is left alone for this long, so
/// a broken image service is not hit again after every turn.
const FAILURE_BACKOFF: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Jobs {
    /// Chats with a runner going. The value says another pass was asked for
    /// while the runner was busy.
    running: Mutex<HashMap<String, bool>>,
    failures: Mutex<HashMap<String, Instant>>,
}

impl Jobs {
    /// Ask for a pass over the chat. True when the caller has to start the
    /// runner; a runner that is already going is told to make one more pass.
    fn request(&self, chat_id: &str) -> bool {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        match running.get_mut(chat_id) {
            Some(again) => {
                *again = true;
                false
            }
            None => {
                running.insert(chat_id.to_string(), false);
                true
            }
        }
    }

    /// Whether the runner has to make another pass. When not, the chat is freed.
    fn next_pass(&self, chat_id: &str) -> bool {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        match running.get_mut(chat_id) {
            Some(again) if *again => {
                *again = false;
                true
            }
            _ => {
                running.remove(chat_id);
                false
            }
        }
    }

    fn release(&self, chat_id: &str) {
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(chat_id);
    }

    fn busy(&self, chat_id: &str) -> bool {
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(chat_id)
    }

    fn note_failure(&self, key: &str) {
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.to_string(), Instant::now());
    }

    fn recently_failed(&self, key: &str) -> bool {
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .is_some_and(|at| at.elapsed() < FAILURE_BACKOFF)
    }
}

static JOBS: LazyLock<Jobs> = LazyLock::new(Jobs::default);

fn failure_key(chat_id: &str, character: &str) -> String {
    format!("{chat_id}/{character}")
}

/// Whether a portrait redraw is queued or running for this chat.
pub(crate) fn is_busy(chat_id: &str) -> bool {
    JOBS.busy(chat_id)
}

/// Whether pictures can be drawn here right now.
fn capable(state: &AppState) -> bool {
    image_generation_enabled(state)
        && !(state.settings.image_provider(None) == IMAGE_PROVIDER_LOCAL && state.sidecar.is_none())
}

fn runnable(chat_id: &str, candidates: Vec<Candidate>) -> Vec<Candidate> {
    candidates
        .into_iter()
        .filter(|candidate| !JOBS.recently_failed(&failure_key(chat_id, &candidate.key)))
        .collect()
}

/// Whether the chat has a portrait that should be drawn again, so the caller
/// schedules the job only when there is something for it to do.
pub(crate) fn needed(state: &AppState, runtime: &DialogRuntime) -> bool {
    capable(state)
        && !runnable(
            &runtime.chat_id,
            redraw_candidates(
                runtime,
                &state.settings.image_style(None),
                state.settings.image_redraw_min_turns(None),
            ),
        )
        .is_empty()
}

/// Start (or extend) the redraw job of a chat after a turn was committed.
pub(crate) fn schedule(state: &AppState, chat_id: &str) {
    if !capable(state) || !JOBS.request(chat_id) {
        return;
    }
    let state = state.clone();
    let chat_id = chat_id.to_string();
    tokio::spawn(async move {
        struct Release(String);
        impl Drop for Release {
            fn drop(&mut self) {
                JOBS.release(&self.0);
            }
        }
        let _release = Release(chat_id.clone());
        loop {
            process(&state, &chat_id).await;
            if !JOBS.next_pass(&chat_id) {
                break;
            }
        }
    });
}

/// One pass: look at the saved chat, draw what is out of date without holding
/// its lock, then merge what came out.
async fn process(state: &AppState, chat_id: &str) {
    let style = state.settings.image_style(None);
    let min_turns = state.settings.image_redraw_min_turns(None);
    let (planned, client) = match with_chat(state, chat_id.to_string(), move |runtime| {
        (
            redraw_candidates(runtime, &style, min_turns),
            chat_client(runtime),
        )
    })
    .await
    {
        Ok((planned, client)) => (runnable(chat_id, planned), client),
        Err(_) => return,
    };
    if planned.is_empty() {
        return;
    }

    let drawn = join_all(
        planned
            .into_iter()
            .map(|candidate| draw(state, client.as_ref(), candidate)),
    )
    .await;
    let mut finished = Vec::new();
    for (candidate, result) in drawn {
        match result.and_then(|value| {
            dialog_visual_asset(&value)
                .map_err(|message| ImageServiceError::new(StatusCode::BAD_GATEWAY, message))
        }) {
            Ok(asset) => finished.push((candidate, asset)),
            Err(error) => {
                tracing::warn!(
                    character = candidate.key,
                    status = %error.status,
                    error = %error.message,
                    "portrait redraw failed"
                );
                JOBS.note_failure(&failure_key(chat_id, &candidate.key));
            }
        }
    }
    if finished.is_empty() {
        return;
    }
    let _ = with_chat_saved(state, chat_id.to_string(), move |runtime| {
        let turn = runtime.turn_count;
        for (candidate, asset) in finished {
            merge_redraw(&mut runtime.visual_assets, &candidate, asset, turn);
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_request_joins_the_running_pass_instead_of_starting_another() {
        let jobs = Jobs::default();
        assert!(!jobs.busy("chat"));
        assert!(jobs.request("chat"), "the first caller starts the runner");
        assert!(jobs.busy("chat"));
        assert!(
            !jobs.request("chat"),
            "a runner is going: it is told instead"
        );
        assert!(jobs.request("other"), "chats are independent");

        assert!(jobs.next_pass("chat"), "one more pass was asked for");
        assert!(jobs.busy("chat"));
        assert!(!jobs.next_pass("chat"), "nothing more: the chat is freed");
        assert!(!jobs.busy("chat"));
        assert!(jobs.busy("other"));
        assert!(jobs.request("chat"), "and can be started again");
    }

    #[test]
    fn a_runner_that_dies_frees_its_chat() {
        let jobs = Jobs::default();
        jobs.request("chat");
        jobs.release("chat");
        assert!(!jobs.busy("chat"));
        assert!(!jobs.next_pass("chat"));
    }

    #[test]
    fn a_failed_character_is_left_alone_for_a_while() {
        let jobs = Jobs::default();
        let key = failure_key("chat", "mira");
        assert!(!jobs.recently_failed(&key));
        jobs.note_failure(&key);
        assert!(jobs.recently_failed(&key));
        assert!(!jobs.recently_failed(&failure_key("chat", "ada")));
        assert!(!jobs.recently_failed(&failure_key("other", "mira")));
    }
}
