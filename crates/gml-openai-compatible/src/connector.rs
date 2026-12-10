use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;

use gml_config::{Config, RuntimeSettings};
use gml_llm::{
    Backend, ConfiguredEndpoint, ConnectorDescriptor, ConnectorEndpoint, ConnectorError,
    ConnectorId, ModelConnector, ModelDescriptor,
};

use crate::catalog::descriptors;
use crate::endpoint::{Endpoint, Transport};
use crate::OpenAICompatClient;

/// Connector for configurable OpenAI-compatible chat-completions endpoints.
pub struct OpenAICompatConnector {
    config: Arc<Config>,
    settings: Arc<RuntimeSettings>,
    transport: Transport,
    endpoint_path: PathBuf,
}

impl OpenAICompatConnector {
    pub async fn discover(config: Arc<Config>, settings: Arc<RuntimeSettings>) -> Self {
        let endpoint_path = settings
            .settings_path()
            .with_file_name("connectors")
            .join("openai-compatible")
            .join("endpoint.json");
        let transport = match Endpoint::read(&endpoint_path) {
            Ok(endpoint) => {
                let transport = Transport::new(endpoint);
                transport
                    .refresh("", config.use_llama_template_kwargs)
                    .await;
                transport
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Transport::from_discovery(&config).await
            }
            Err(error) => {
                eprintln!(
                    "Could not load the OpenAI-compatible connection ({:?})",
                    error.kind()
                );
                Transport::new(Endpoint::unconfigured())
            }
        };
        Self {
            config,
            settings,
            transport,
            endpoint_path,
        }
    }

    pub(crate) fn id() -> ConnectorId {
        ConnectorId::new("openai-compatible").expect("openai-compatible connector id is valid")
    }

    fn client(&self, model: &str) -> OpenAICompatClient {
        OpenAICompatClient::with_transport(
            self.config.clone(),
            self.settings.clone(),
            self.transport.clone(),
            model.to_owned(),
        )
    }
}

#[async_trait]
impl ModelConnector for OpenAICompatConnector {
    fn default_model_id(&self) -> String {
        self.transport.snapshot().default_model.clone()
    }

    fn legacy_backend_ids(&self) -> &'static [&'static str] {
        &[
            "openai-compatible",
            "openai",
            "openai_compat",
            "llamacpp",
            "llama.cpp",
        ]
    }

    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor::new(Self::id(), "OpenAI-compatible")
            .expect("static OpenAI-compatible descriptor is valid")
    }

    fn endpoint(&self) -> Option<ConnectorEndpoint> {
        Some(self.transport.snapshot().public())
    }

    async fn configure_endpoint(
        &self,
        base_url: &str,
        api_key: Option<&str>,
    ) -> Result<ConfiguredEndpoint, ConnectorError> {
        self.transport
            .configure(
                &self.endpoint_path,
                base_url,
                api_key,
                self.config.use_llama_template_kwargs,
            )
            .await
    }

    async fn list_models(&self) -> Result<Vec<ModelDescriptor>, ConnectorError> {
        let default_model = self.default_model_id();
        let client = self.client(&default_model);
        let mut models = descriptors(
            &client.advertised_models().await,
            self.config.use_llama_template_kwargs,
        );
        if models.is_empty() {
            let mut configured = ModelDescriptor::new(&default_model, &default_model)?;
            configured.configured_fallback = true;
            models.push(configured);
        }
        Ok(models)
    }

    fn create_backend(&self, model_id: &str) -> Arc<dyn Backend> {
        Arc::new(self.client(model_id))
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn discover_uses_the_advertised_model_as_default() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 2048];
            let size = socket.read(&mut request).await.unwrap();
            let request = String::from_utf8_lossy(&request[..size]);
            assert!(request.starts_with("GET /v1/models "));
            let body = r#"{"data":[{"id":"advertised-model"}]}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        });

        let mut config = Config::from_env();
        config.model.clear();
        config.api_base = format!("http://{address}");
        let dir = tempfile::tempdir().unwrap();
        let settings = RuntimeSettings::new(&config, dir.path().join("settings.json"));
        let connector = OpenAICompatConnector::discover(Arc::new(config), Arc::new(settings)).await;

        assert_eq!(connector.default_model_id(), "advertised-model");
        server.await.unwrap();
    }
}
