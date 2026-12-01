use axum::http::StatusCode;
use gml_llm::Backend;
use sha2::{Digest, Sha256};

use super::{creature_prompt, ensure, English};
use crate::{AppState, ImageServiceError};

#[derive(Clone, Copy)]
pub(crate) enum BestiaryText<'a> {
    Description { style: &'a str },
    Style,
}

impl BestiaryText<'_> {
    pub(crate) async fn prepare<'a>(
        self,
        state: &AppState,
        source: &str,
        client: impl FnOnce() -> Result<&'a dyn Backend, ImageServiceError>,
    ) -> Result<English, ImageServiceError> {
        let (kind, style) = match self {
            Self::Description { style } => ("description", style),
            Self::Style => ("style", ""),
        };
        let mut digest = Sha256::new();
        digest.update(style.as_bytes());
        digest.update([0]);
        digest.update(source.as_bytes());
        let key = format!("{kind}/{:x}", digest.finalize());
        let _guard = state
            .resource_lock(format!("bestiary/prompt/{key}"))
            .lock_owned()
            .await;
        let store = state.store.clone();
        let lookup = key.clone();
        let cached = tokio::task::spawn_blocking(move || store.bestiary_prepared_prompt(&lookup))
            .await
            .map_err(cache_error)?
            .map_err(cache_error)?;
        if let Some(text) = cached {
            return Ok(English(text));
        }
        let prepared = match self {
            Self::Description { style } => creature_prompt(client()?, source, style).await?,
            Self::Style => ensure(client()?, source).await?,
        };
        crate::image_content::check_rating(
            prepared.as_str(),
            state.settings.image_content_rating(None),
        )?;
        let store = state.store.clone();
        tokio::task::spawn_blocking(move || store.save_bestiary_prepared_prompt(&key, prepared.0))
            .await
            .map_err(cache_error)?
            .map(English)
            .map_err(cache_error)
    }
}

fn cache_error(error: impl std::fmt::Display) -> ImageServiceError {
    ImageServiceError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}
