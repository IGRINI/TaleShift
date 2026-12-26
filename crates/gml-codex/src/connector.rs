//! Codex implementation of the provider-neutral connector boundary.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use gml_config::{Config, RuntimeSettings};
use gml_llm::{
    Backend, ConnectorAuthKind, ConnectorAuthMethod, ConnectorAuthStart, ConnectorAuthStatus,
    ConnectorCapability, ConnectorDescriptor, ConnectorError, ConnectorId, ImageGenerationRequest,
    ImageGenerationResult, ModelConnector, ModelDescriptor,
};

use crate::client::ModelProtocols;
use crate::transport::Transport;
use crate::{
    ensure_fresh_credential, is_near_expiry, load_credential, revoke_credential, CodexClient,
};

pub struct CodexConnector {
    config: Arc<Config>,
    settings: Arc<RuntimeSettings>,
    http: Transport,
    protocols: Arc<ModelProtocols>,
    login: crate::oauth::LoginFlow,
}

impl CodexConnector {
    pub fn new(config: Arc<Config>, settings: Arc<RuntimeSettings>) -> Self {
        Self {
            http: Transport::new(&config),
            config,
            settings,
            protocols: Default::default(),
            login: Default::default(),
        }
    }

    fn client(&self) -> CodexClient {
        CodexClient::with_shared(
            self.config.clone(),
            self.settings.clone(),
            self.protocols.clone(),
            self.http.clone(),
        )
    }

    fn id() -> ConnectorId {
        ConnectorId::new("codex").expect("codex connector id is valid")
    }

    fn fallback_model(&self) -> String {
        if !self.config.codex_model.trim().is_empty() {
            self.config.codex_model.trim().to_string()
        } else if !self.config.model.trim().is_empty() {
            self.config.model.trim().to_string()
        } else {
            "gpt-5.4".to_string()
        }
    }
}

#[async_trait]
impl ModelConnector for CodexConnector {
    fn default_model_id(&self) -> String {
        self.fallback_model()
    }

    fn legacy_backend_ids(&self) -> &'static [&'static str] {
        &["codex", "codex-oauth"]
    }

    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor::new(Self::id(), "Codex")
            .and_then(|descriptor| {
                descriptor.with_auth_method(ConnectorAuthMethod::new(
                    "chatgpt",
                    "ChatGPT OAuth",
                    ConnectorAuthKind::BrowserOauth,
                )?)
            })
            .expect("static Codex descriptor is valid")
            .with_capability(ConnectorCapability::ImageGeneration)
    }

    async fn auth_status(&self) -> Result<ConnectorAuthStatus, ConnectorError> {
        if let Some(status) = self.login.status().await {
            return Ok(status);
        }
        let Some(mut credential) =
            load_credential().map_err(|error| ConnectorError::operation(Self::id(), error))?
        else {
            return Ok(ConnectorAuthStatus::SignedOut);
        };
        if is_near_expiry(&credential) {
            credential = match ensure_fresh_credential(&self.http.auth, &self.config).await {
                Ok(fresh) => fresh,
                Err(error) if error.requires_sign_in() => {
                    return Ok(ConnectorAuthStatus::Expired { message: None })
                }
                Err(error) => return Err(ConnectorError::operation(Self::id(), error)),
            };
        }
        Ok(ConnectorAuthStatus::SignedIn {
            account_label: credential.account_id,
        })
    }

    async fn start_auth(
        &self,
        method_id: &str,
        ui_language: Option<&str>,
    ) -> Result<ConnectorAuthStart, ConnectorError> {
        if method_id != "chatgpt" {
            return Err(ConnectorError::UnknownAuthMethod {
                connector_id: Self::id(),
                method_id: method_id.to_string(),
            });
        }
        self.login
            .start(self.http.auth.clone(), self.config.clone(), ui_language)
            .await
            .map_err(|error| ConnectorError::operation(Self::id(), error))
    }

    async fn cancel_auth(&self) -> Result<(), ConnectorError> {
        self.login.cancel().await;
        Ok(())
    }

    async fn logout_auth(&self) -> Result<(), ConnectorError> {
        self.login.cancel().await;
        revoke_credential(&self.http.auth, &self.config)
            .await
            .map_err(|error| ConnectorError::operation(Self::id(), error))
    }

    async fn list_models(&self) -> Result<Vec<ModelDescriptor>, ConnectorError> {
        let client = self.client();
        let mut models = Vec::new();
        let rows = client
            .list_models_inner()
            .await
            .map_err(|error| ConnectorError::operation(Self::id(), error))?;
        self.protocols.update(&rows);
        for value in rows {
            let Some(id) = value.get("id").and_then(Value::as_str) else {
                continue;
            };
            let display_name = value.get("name").and_then(Value::as_str).unwrap_or(id);
            let selectable = value
                .get("supported")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if let Ok(mut model) = ModelDescriptor::new(id, display_name) {
                model.context_window = value["context_window"].as_i64();
                model.supported_speeds = gml_llm::GameSpeed::advertised(&value);
                model.supported_reasoning_efforts =
                    Some(gml_config::supported_reasoning_efforts(value.as_object()));
                model.supports_reasoning_summaries =
                    value["supports_reasoning_summaries"].as_bool();
                models.push(model.with_selectable(selectable));
            }
        }
        if models.is_empty() {
            let fallback = self.fallback_model();
            let mut configured = ModelDescriptor::new(&fallback, fallback.clone())?;
            configured.configured_fallback = true;
            models.push(configured);
        }
        Ok(models)
    }

    async fn generate_images(
        &self,
        request: &ImageGenerationRequest,
    ) -> Result<ImageGenerationResult, ConnectorError> {
        self.client().generate_images(request, Self::id()).await
    }

    fn create_backend(&self, model_id: &str) -> Arc<dyn Backend> {
        let client = Arc::new(self.client());
        client.set_model(model_id);
        client
    }
}
