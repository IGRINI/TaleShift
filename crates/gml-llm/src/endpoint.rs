use serde::Serialize;

/// Connection settings safe to expose to a connector's settings form.
#[derive(Debug, Serialize)]
pub struct ConnectorEndpoint {
    pub base_url: String,
    pub has_api_key: bool,
}

#[derive(Debug)]
pub struct ConfiguredEndpoint {
    pub endpoint: ConnectorEndpoint,
    pub models: Vec<crate::ModelDescriptor>,
    pub default_model_id: String,
}
