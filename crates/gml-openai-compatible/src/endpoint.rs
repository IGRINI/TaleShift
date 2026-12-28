use std::collections::HashMap;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use gml_config::Config;
use gml_llm::connector::validate_model_catalog;
use gml_llm::{ConfiguredEndpoint, ConnectorEndpoint, ConnectorError, ModelDescriptor};
use reqwest::{Client, Method, RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::{descriptors, model_rows};
use crate::OpenAICompatConnector;

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Endpoint {
    base_url: String,
    api_root: String,
    api_key: String,
    pub default_model: String,
    #[serde(skip)]
    models: RwLock<Option<HashMap<String, ModelDescriptor>>>,
}

impl Endpoint {
    pub fn unconfigured() -> Self {
        Self {
            default_model: "default".into(),
            ..Self::default()
        }
    }

    fn from_env(cfg: &Config) -> Self {
        let base = if cfg.api_base.trim().is_empty() {
            &cfg.llama_host
        } else {
            &cfg.api_base
        };
        let base_url = base.trim().trim_end_matches('/').to_owned();
        let api_root = if base_url.ends_with("/v1") {
            base_url.clone()
        } else {
            format!("{base_url}/v1")
        };
        Self {
            base_url,
            api_root,
            api_key: cfg.api_key.trim().into(),
            models: RwLock::default(),
            default_model: if cfg.model.trim().is_empty() {
                "default".into()
            } else {
                cfg.model.clone()
            },
        }
    }

    pub fn remember_models(&self, rows: &[Value]) {
        let models = descriptors(rows, false)
            .into_iter()
            .map(|model| (model.id.clone(), model))
            .collect();
        *self.models.write().expect("models lock") = Some(models);
    }

    pub fn capabilities(
        &self,
        model: &str,
        llama_kwargs: bool,
    ) -> (Option<Vec<String>>, Vec<gml_llm::GameSpeed>) {
        let cache = self.models.read().expect("models lock");
        let descriptor = cache.as_ref().and_then(|models| models.get(model));
        let levels = descriptor
            .and_then(|row| row.supported_reasoning_efforts.clone())
            .or_else(|| (!llama_kwargs && cache.is_some()).then(Vec::new));
        let speeds = descriptor
            .map(|row| row.supported_speeds.clone())
            .unwrap_or_default();
        (levels, speeds)
    }

    pub fn public(&self) -> ConnectorEndpoint {
        ConnectorEndpoint {
            base_url: normalized_url(&self.base_url).unwrap_or_default(),
            has_api_key: !self.api_key.is_empty(),
        }
    }

    fn request(&self, http: &Client, method: Method, path: &str) -> RequestBuilder {
        let request = http.request(method, format!("{}/{path}", self.api_root));
        if self.api_key.is_empty() {
            request
        } else {
            request.bearer_auth(&self.api_key)
        }
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        Ok(serde_json::from_reader(std::fs::File::open(path)?)?)
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        let dir = path.parent().expect("connector configuration directory");
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut file, self)?;
        file.flush()?;
        file.persist(path)?;
        Ok(())
    }
}

fn error(message: impl std::fmt::Display) -> ConnectorError {
    ConnectorError::operation(OpenAICompatConnector::id(), message)
}

fn normalized_url(input: &str) -> Result<String, ConnectorError> {
    let url = Url::parse(input.trim()).map_err(|_| error("invalid endpoint URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(error(
            "expected an HTTP(S) base URL without credentials, query or fragment",
        ));
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn api_roots(base: &str) -> Vec<String> {
    let url = Url::parse(base).expect("normalized endpoint URL");
    match url.path() {
        "/" => vec![format!("{base}/v1"), base.to_owned()],
        path if path.ends_with("/v1") => vec![base.to_owned()],
        "/api" => vec![
            base.to_owned(),
            format!("{base}/v1"),
            format!("{}/v1", url.origin().ascii_serialization()),
        ],
        _ => vec![base.to_owned(), format!("{base}/v1")],
    }
}

#[derive(Clone)]
pub(crate) struct Transport {
    http: Client,
    current: Arc<RwLock<Arc<Endpoint>>>,
}

impl Transport {
    pub fn from_config(cfg: &Config) -> Self {
        Self::new(Endpoint::from_env(cfg))
    }

    pub fn new(endpoint: Endpoint) -> Self {
        Self {
            http: Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(600))
                .pool_idle_timeout(None)
                .build()
                .unwrap_or_else(|_| Client::new()),
            current: Arc::new(RwLock::new(Arc::new(endpoint))),
        }
    }

    pub fn snapshot(&self) -> Arc<Endpoint> {
        self.current.read().expect("endpoint lock").clone()
    }

    pub fn models_request(&self, endpoint: &Endpoint) -> RequestBuilder {
        endpoint.request(&self.http, Method::GET, "models")
    }

    pub fn completion_request(
        &self,
        endpoint: &Arc<Endpoint>,
    ) -> Result<RequestBuilder, gml_llm::BackendError> {
        if !Arc::ptr_eq(&self.snapshot(), endpoint) {
            return Err(gml_llm::BackendError::new(
                "Connection changed during model generation",
            ));
        }
        Ok(endpoint.request(&self.http, Method::POST, "chat/completions"))
    }

    pub async fn from_discovery(cfg: &Config) -> Self {
        let transport = Self::from_config(cfg);
        let current = transport.snapshot();
        if cfg.model.trim().is_empty()
            || Url::parse(&current.base_url).is_ok_and(|url| {
                let path = url.path().trim_end_matches('/');
                !path.is_empty() && !path.ends_with("/v1")
            })
        {
            transport
                .refresh(&cfg.model, cfg.use_llama_template_kwargs)
                .await;
        }
        transport
    }

    pub async fn refresh(&self, preferred_model: &str, llama_kwargs: bool) {
        let current = self.snapshot();
        if let Ok((mut endpoint, _)) = self
            .probe(&current, &current.base_url, None, llama_kwargs)
            .await
        {
            if !preferred_model.trim().is_empty() {
                endpoint.default_model = preferred_model.into();
            }
            *self.current.write().expect("endpoint lock") = Arc::new(endpoint);
        }
    }

    pub async fn configure(
        &self,
        path: &Path,
        base: &str,
        key: Option<&str>,
        llama_kwargs: bool,
    ) -> Result<ConfiguredEndpoint, ConnectorError> {
        let before = self.snapshot();
        let (endpoint, models) = self.probe(&before, base, key, llama_kwargs).await?;
        let mut current = self.current.write().expect("endpoint lock");
        if !Arc::ptr_eq(&before, &current) {
            return Err(ConnectorError::http_operation(
                OpenAICompatConnector::id(),
                "configure endpoint",
                409,
                "connection changed during model discovery",
            ));
        }
        endpoint.write(path).map_err(error)?;
        let configured = ConfiguredEndpoint {
            endpoint: endpoint.public(),
            models,
            default_model_id: endpoint.default_model.clone(),
        };
        *current = Arc::new(endpoint);
        Ok(configured)
    }

    async fn probe(
        &self,
        current: &Endpoint,
        base: &str,
        key: Option<&str>,
        llama_kwargs: bool,
    ) -> Result<(Endpoint, Vec<ModelDescriptor>), ConnectorError> {
        let base_url = normalized_url(base)?;
        let same_endpoint = Some(&base_url) == normalized_url(&current.base_url).ok().as_ref();
        let api_key = key
            .unwrap_or(if same_endpoint { &current.api_key } else { "" })
            .trim();
        reqwest::header::HeaderValue::from_str(api_key)
            .map_err(|_| error("invalid bearer token"))?;
        let mut endpoint = Endpoint {
            base_url: base_url.clone(),
            api_key: api_key.into(),
            api_root: String::new(),
            default_model: String::new(),
            models: RwLock::default(),
        };
        for root in api_roots(&base_url) {
            endpoint.api_root = root;
            let response = endpoint
                .request(&self.http, Method::GET, "models")
                .timeout(Duration::from_secs(5))
                .send()
                .await
                .map_err(error)?;
            let status = response.status();
            if matches!(
                status,
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ) {
                continue;
            }
            if !status.is_success() {
                return Err(ConnectorError::http_operation(
                    OpenAICompatConnector::id(),
                    "list models",
                    status.as_u16(),
                    "model server rejected the request",
                ));
            }
            let Ok(data) = response.json::<Value>().await else {
                continue;
            };
            if !data["data"].is_array() && !data["models"].is_array() {
                continue;
            }
            let rows = model_rows(&data);
            let models = descriptors(&rows, llama_kwargs);
            validate_model_catalog(&OpenAICompatConnector::id(), &models)?;
            let first = models
                .first()
                .ok_or_else(|| error("the model server lists no selectable models"))?;
            let default = models
                .iter()
                .find(|m| same_endpoint && m.id == current.default_model)
                .unwrap_or(first);
            endpoint.default_model.clone_from(&default.id);
            endpoint.remember_models(&rows);
            return Ok((endpoint, models));
        }
        Err(error("no OpenAI-compatible model catalog at this URL"))
    }
}
