use base64::{engine::general_purpose::STANDARD, Engine};
use gml_config::{CODEX_IMAGE_MODEL, CODEX_IMAGE_REFERENCES};
use gml_llm::{ConnectorError, ConnectorId, ImageGenerationRequest, ImageGenerationResult};
use serde_json::{json, Value};

use super::CodexClient;
use crate::openai_images::{send, size, validate};

impl CodexClient {
    pub(crate) async fn generate_images(
        &self,
        request: &ImageGenerationRequest,
        id: ConnectorId,
    ) -> Result<ImageGenerationResult, ConnectorError> {
        let timeout = validate(&id, request, &self.cfg, CODEX_IMAGE_REFERENCES)?;
        let mut body = json!({
            "model": CODEX_IMAGE_MODEL, "prompt": request.prompt, "quality": "auto",
            "size": size(request, true),
        });
        if request.count > 1 {
            body["n"] = json!(request.count);
        }
        let operation = if request.references.is_empty() {
            "generations"
        } else {
            let images = request.references.iter().map(|reference| {
                let mime = match reference.media_type.as_str() {
                    "image/jpg" => "image/jpeg",
                    mime => mime,
                };
                let bytes = STANDARD.encode(&reference.bytes);
                json!({"image_url":format!("data:{mime};base64,{bytes}")})
            });
            body["images"] = Value::Array(images.collect());
            "edits"
        };
        let base = self.cfg.codex_base_url.trim_end_matches('/');
        let headers = self
            .auth_headers(false, false)
            .await
            .map_err(|e| ConnectorError::operation(id.clone(), e))?;
        let http = self
            .http
            .api
            .post(format!("{base}/images/{operation}"))
            .headers(headers)
            .timeout(timeout)
            .json(&body);
        send(http, id, CODEX_IMAGE_MODEL, request.count).await
    }
}
