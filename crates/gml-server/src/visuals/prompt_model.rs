use std::sync::{Arc, OnceLock};

use axum::http::StatusCode;
use gml_llm::{Backend, ModelBinding};

use crate::{AppState, ImageServiceError};

pub(crate) async fn validate_setting(
    state: &AppState,
    value: &serde_json::Value,
) -> Result<(), String> {
    let binding: Option<ModelBinding> =
        serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    let Some(binding) = binding else {
        return Ok(());
    };
    if state.settings.image_prompt_binding().as_ref() == Some(&binding) {
        return Ok(());
    }
    if state.store.connector_registry().is_none()
        && binding.connector_id() != state.store.default_binding().connector_id()
    {
        return Err(format!("unknown connector: {}", binding.connector_id()));
    }
    crate::validate_binding_for_use(state, &binding).await
}

pub(crate) struct PromptModel<'a> {
    state: &'a AppState,
    fallback: &'a ModelBinding,
    selected: Option<ModelBinding>,
    client: OnceLock<Result<Arc<dyn Backend>, String>>,
}

impl<'a> PromptModel<'a> {
    pub(crate) fn new(state: &'a AppState, fallback: &'a ModelBinding) -> Self {
        Self {
            state,
            fallback,
            selected: state.settings.image_prompt_binding(),
            client: OnceLock::new(),
        }
    }

    fn open(&self, binding: &ModelBinding) -> Result<Arc<dyn Backend>, String> {
        self.state
            .store
            .clients_for_binding(binding)
            .map(|(client, _, _)| client)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn client(&self) -> Result<&dyn Backend, ImageServiceError> {
        self.client
            .get_or_init(|| self.open(self.selected.as_ref().unwrap_or(self.fallback)))
            .as_deref()
            .map_err(|why| ImageServiceError::new(StatusCode::BAD_GATEWAY, why.clone()))
    }

    pub(super) fn vision_client(&self) -> Result<Arc<dyn Backend>, String> {
        self.open(self.fallback)
    }
}
