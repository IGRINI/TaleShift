use async_trait::async_trait;
use serde::Serialize;

use crate::{ConnectorError, ImageGenerationRequest, ImageGenerationResult};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    Missing,
    File,
    Environment,
}

#[async_trait]
pub trait ImageApi: Send + Sync {
    fn key_source(&self) -> KeySource;
    fn set_key(&self, key: Option<&str>) -> Result<(), ConnectorError>;
    async fn generate_images(
        &self,
        request: &ImageGenerationRequest,
    ) -> Result<ImageGenerationResult, ConnectorError>;
}
