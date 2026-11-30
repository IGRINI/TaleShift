//! Image models are prompted in English only. The world, its characters and the
//! GM write in the story's language, so a prompt built from them is put into
//! English by the chat's own model before it leaves the application. Prompts that
//! are English already are untouched; the same text is translated once.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use gml_llm::Backend;
use gml_types::Role;
use serde_json::{json, Value};

const TIMEOUT: Duration = Duration::from_secs(120);
const SYSTEM: &str = "You translate text-to-image prompts into English. The prompt is a list of \
labelled fields written for an image model. Translate every value into plain, concrete English \
and keep the structure, the labels, the order and every numbered image reference exactly as written. \
Write names in Latin letters (transliterate them). Do not add, drop or explain anything. \
Answer with one JSON object: {\"prompt\": \"...\"}.";

static CACHE: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

fn has_cyrillic(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x0400..=0x052f | 0x2de0..=0x2dff | 0xa640..=0xa69f))
}

/// The prompt in English, or `None` when the model could not provide it. A
/// prompt without Cyrillic text is returned as it is.
pub(crate) async fn in_english(client: &dyn Backend, prompt: &str) -> Option<String> {
    if !has_cyrillic(prompt) {
        return Some(prompt.to_string());
    }
    if let Some(done) = CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(prompt)
    {
        return Some(done.clone());
    }
    let messages = json!([
        {"role": "system", "content": SYSTEM},
        {"role": "user", "content": prompt},
    ]);
    let reply = tokio::time::timeout(
        TIMEOUT,
        client.chat_json(&messages, Some(false), Role::Compact.as_str()),
    )
    .await
    .map_err(|_| tracing::warn!("prompt translation timed out"))
    .ok()?
    .map_err(|error| tracing::warn!(%error, "prompt translation failed"))
    .ok()?;
    let translated = reply
        .get("prompt")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if translated.is_empty() || has_cyrillic(&translated) {
        tracing::warn!("prompt translation still contains Cyrillic text");
        return None;
    }
    CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(prompt.to_string(), translated.clone());
    Some(translated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cyrillic_text_needs_translating() {
        assert!(has_cyrillic("Имя: Борин."));
        assert!(!has_cyrillic("Name: Borin — a smith, café “x”."));
    }
}
