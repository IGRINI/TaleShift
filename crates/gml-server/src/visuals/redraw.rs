use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

const BACKOFF: Duration = Duration::from_secs(600);
static FAILURES: LazyLock<Mutex<HashMap<(String, String), Instant>>> =
    LazyLock::new(Mutex::default);

pub(super) fn failed(chat: &str, key: &str) {
    let mut entries = FAILURES.lock().unwrap_or_else(PoisonError::into_inner);
    entries.retain(|_, time| time.elapsed() < BACKOFF);
    entries.insert((chat.to_owned(), key.to_owned()), Instant::now());
}

pub(super) fn clear_failure(chat: &str, key: &str) {
    FAILURES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(chat.to_owned(), key.to_owned()));
}

pub(super) fn can_retry(chat: &str, key: &str) -> bool {
    !FAILURES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&(chat.to_owned(), key.to_owned()))
        .is_some_and(|time| time.elapsed() < BACKOFF)
}
