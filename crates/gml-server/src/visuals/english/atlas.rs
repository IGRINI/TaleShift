use std::collections::{BTreeMap, BTreeSet};

use axum::http::StatusCode;
use gml_prompts::{render_prompt, PromptId};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use whatlang::{detect, Lang};

use super::{ask, prepared, ATTEMPTS};
use crate::visuals::prompt_model::PromptModel;
use crate::{AppState, ImageServiceError};

fn needs_translation(text: &str) -> bool {
    if text.chars().any(|c| c.is_alphabetic() && !c.is_ascii()) {
        return true;
    }
    text.split(['.', '!', '?', ':', ';', ',', '\n'])
        .any(|phrase| {
            phrase.split_whitespace().count() >= 4
                && detect(phrase)
                    .is_some_and(|language| language.is_reliable() && language.lang() != Lang::Eng)
        })
}

fn read_terms(reply: &Map<String, Value>, count: usize) -> Option<Vec<String>> {
    let rows = reply.get("translations")?.as_object()?;
    if rows.len() != count {
        return None;
    }
    (0..count)
        .map(|i| {
            let text = rows.get(&i.to_string())?.as_str()?.trim();
            valid_translation(text).then(|| text.to_owned())
        })
        .collect()
}

fn valid_translation(text: &str) -> bool {
    text.bytes().any(|c| c.is_ascii_alphabetic()) && !needs_translation(text)
}

fn translation_failure(status: StatusCode) -> ImageServiceError {
    ImageServiceError::new(
        status,
        "The text model did not return a complete English translation of the map.",
    )
    .with_code("atlas_translation_failed")
}

fn provider_failure(error: ImageServiceError) -> ImageServiceError {
    if error.code == Some("image_prompt_timeout") {
        return error;
    }
    ImageServiceError::new(error.status, "The map translation model is unavailable. Check the prompt model or the map's text model and try again.")
        .with_code("atlas_translation_unavailable")
}

async fn translate_batch(
    state: &AppState,
    writer: &PromptModel<'_>,
    terms: &[&str],
) -> Result<Vec<String>, ImageServiceError> {
    let input = json!([writer.binding(), terms]).to_string();
    let key = format!(
        "atlas-translation-v1/{:x}",
        Sha256::digest(input.as_bytes())
    );
    let cached = prepared::cached(state, key, async {
        let client = writer.client().map_err(provider_failure)?;
        let rows: BTreeMap<_, _> = terms.iter().enumerate().map(|(i, s)| (i.to_string(), s)).collect();
        let system = render_prompt(PromptId::VisualAtlasTranslation, json!({}))
            .expect("embedded map translation instructions");
        let mut messages = vec![
            json!({"role":"system","content":system}),
            json!({"role":"user","content":json!({"terms":rows}).to_string()}),
        ];
        for attempt in 1..=ATTEMPTS {
            crate::image_debug::step("prompt_write", Some(attempt));
            let reply = ask(client, &messages).await.map_err(provider_failure)?;
            if let Some(translations) = read_terms(&reply, terms.len()) {
                return serde_json::to_string(&translations).map_err(prepared::cache_error);
            }
            messages.push(json!({"role":"assistant","content":json!(reply).to_string()}));
            messages.push(json!({"role":"user","content":"Return a nonempty English translation for every original key, using the same keys in the translations object."}));
        }
        Err(translation_failure(StatusCode::BAD_GATEWAY))
    }).await?;
    let rows: Vec<String> = serde_json::from_str(&cached).map_err(prepared::cache_error)?;
    if rows.len() != terms.len() || rows.iter().any(|text| !valid_translation(text)) {
        return Err(translation_failure(StatusCode::INTERNAL_SERVER_ERROR));
    }
    Ok(rows)
}

pub(crate) async fn translate_atlas_terms(
    state: &AppState,
    writer: &PromptModel<'_>,
    terms: &BTreeSet<String>,
) -> Result<BTreeMap<String, String>, ImageServiceError> {
    let error = match translate_terms(state, writer, terms).await {
        Ok(result) => return Ok(result),
        Err(error) => error,
    };
    if !matches!(
        error.code,
        Some("atlas_translation_unavailable" | "image_prompt_timeout" | "atlas_translation_failed")
    ) || error.status == StatusCode::INTERNAL_SERVER_ERROR
    {
        return Err(error);
    }
    let Some(fallback) = writer.atlas_fallback() else {
        return Err(error);
    };
    tracing::warn!(
        code = error.code,
        model = fallback.binding().model_id(),
        "retrying atlas translation with the map's text model"
    );
    translate_terms(state, &fallback, terms).await
}

async fn translate_terms(
    state: &AppState,
    writer: &PromptModel<'_>,
    terms: &BTreeSet<String>,
) -> Result<BTreeMap<String, String>, ImageServiceError> {
    let mut result = BTreeMap::new();
    let mut pending = Vec::new();
    for term in terms {
        if needs_translation(term) {
            pending.push(term.as_str());
        } else {
            result.insert(term.to_owned(), term.to_owned());
        }
    }
    let mut rest = pending.as_slice();
    while let Some((first, tail)) = rest.split_first() {
        let mut bytes = first.len();
        let additional = tail
            .iter()
            .take(31)
            .take_while(|term| {
                bytes += term.len();
                bytes <= 8_000
            })
            .count();
        let (batch, remaining) = rest.split_at(1 + additional);
        let translated = translate_batch(state, writer, batch).await?;
        result.extend(batch.iter().map(|s| (*s).to_owned()).zip(translated));
        rest = remaining;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_checks_each_key_and_rejects_mixed_language_output() {
        assert!(needs_translation("Ivory castles above the озеро."));
        assert!(!needs_translation(
            "Cliffs, deep forests and snow-covered peaks."
        ));
        let read = |rows: Value| read_terms(json!({"translations":rows}).as_object().unwrap(), 2);
        assert_eq!(
            read(json!({"1":"Basalt", "0":"Snow peaks"})).unwrap(),
            ["Snow peaks", "Basalt"]
        );
        assert!(read(json!({"0":"гора", "1":"Basalt"})).is_none());
        assert!(read(json!({"0":"Snow peaks", "1":"  "})).is_none());
        assert!(read(json!({"0":"Snow peaks", "1":"?"})).is_none());
        assert!(read(json!({"0":"Snow peaks", "2":"Basalt"})).is_none());
    }
}
