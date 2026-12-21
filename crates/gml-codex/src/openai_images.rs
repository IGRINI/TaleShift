use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use gml_config::{Config, RuntimeSettings, OPENAI_IMAGE_MODELS, OPENAI_IMAGE_REFERENCES};
use gml_llm::image_api::{ImageApi, KeySource};
use gml_llm::{
    BackendError, ConnectorError, ConnectorId, GeneratedImage, ImageGenerationRequest,
    ImageGenerationResult,
};
use reqwest::{
    multipart::{Form, Part},
    RequestBuilder,
};
use serde_json::{json, Value};

#[cfg(test)]
mod tests;
use gml_config::api_key::ApiKey;

pub struct OpenAIImages {
    config: Arc<Config>,
    http: reqwest::Client,
    key: ApiKey,
}

fn id() -> ConnectorId {
    ConnectorId::new("openai-images").expect("valid image provider")
}

impl OpenAIImages {
    pub fn new(config: Arc<Config>, settings: &RuntimeSettings) -> Result<Self, reqwest::Error> {
        let path = settings
            .settings_path()
            .with_file_name("connectors")
            .join("openai-images")
            .join("auth.json");
        Ok(Self {
            config,
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .build()?,
            key: ApiKey::new(path, std::env::var("OPENAI_API_KEY").ok()),
        })
    }

    fn request(
        &self,
        request: &ImageGenerationRequest,
        model: &str,
        base: &str,
    ) -> Result<RequestBuilder, ConnectorError> {
        let timeout = validate(&id(), request, &self.config, OPENAI_IMAGE_REFERENCES)?;
        if !OPENAI_IMAGE_MODELS.contains(&model) {
            return Err(ConnectorError::operation(
                id(),
                "Unknown OpenAI image model",
            ));
        }
        let key = self.key.get().ok_or_else(|| {
            ConnectorError::http_operation(
                id(),
                "image generation",
                401,
                "OpenAI image API key required",
            )
        })?;
        let size = size(request, model == "gpt-image-2");
        let http = if request.references.is_empty() {
            self.http.post(format!("{base}/generations")).json(&json!({
                "prompt":request.prompt, "model":model, "size":size,
                "quality":"auto", "n":request.count,
            }))
        } else {
            let mut form = Form::new()
                .text("model", model.to_owned())
                .text("prompt", request.prompt.clone())
                .text("n", request.count.to_string())
                .text("quality", "auto")
                .text("size", size);
            for (i, reference) in request.references.iter().enumerate() {
                let (mime, ext) = match reference.media_type.as_str() {
                    "image/png" => ("image/png", "png"),
                    "image/webp" => ("image/webp", "webp"),
                    _ => ("image/jpeg", "jpg"),
                };
                let part = Part::bytes(reference.bytes.clone())
                    .file_name(format!("reference-{i}.{ext}"))
                    .mime_str(mime)
                    .expect("constant image MIME");
                form = form.part("image[]", part);
            }
            self.http.post(format!("{base}/edits")).multipart(form)
        };
        Ok(http.timeout(timeout).bearer_auth(key))
    }
}

#[async_trait]
impl ImageApi for OpenAIImages {
    fn key_source(&self) -> KeySource {
        self.key.source()
    }

    fn set_key(&self, key: Option<&str>) -> Result<(), ConnectorError> {
        self.key.set(key).map_err(|error| ConnectorError::operation(id(), error))
    }

    async fn generate_images(
        &self,
        request: &ImageGenerationRequest,
    ) -> Result<ImageGenerationResult, ConnectorError> {
        let model = request.model.as_deref().unwrap_or(OPENAI_IMAGE_MODELS[0]);
        let http = self.request(request, model, "https://api.openai.com/v1/images")?;
        send(http, id(), model, request.count).await
    }
}

pub(crate) fn validate(
    id: &ConnectorId,
    request: &ImageGenerationRequest,
    config: &Config,
    limit: usize,
) -> Result<Duration, ConnectorError> {
    let invalid = |message| ConnectorError::http_operation(id.clone(), "images", 400, message);
    if request.prompt.trim().is_empty()
        || request.count == 0
        || i64::from(request.count) > config.image_max_batch.clamp(1, 10)
    {
        return Err(invalid("Invalid image prompt or batch size".to_owned()));
    }
    if request.references.len() > limit {
        return Err(invalid(format!(
            "This provider accepts up to {limit} reference images"
        )));
    }
    if request.references.iter().any(|r| {
        r.bytes.is_empty()
            || !matches!(
                r.media_type.as_str(),
                "image/png" | "image/jpeg" | "image/jpg" | "image/webp"
            )
    }) {
        return Err(invalid("Invalid image reference".to_owned()));
    }
    Ok(Duration::from_secs_f64(
        config.image_timeout_seconds.clamp(1.0, 3600.0),
    ))
}

pub(crate) async fn send(
    http: RequestBuilder,
    id: ConnectorId,
    model: &str,
    count: u32,
) -> Result<ImageGenerationResult, ConnectorError> {
    let response = http
        .send()
        .await
        .map_err(|e| ConnectorError::operation(id.clone(), e))?;
    let status = response.status();
    if !status.is_success() {
        let message = match status.as_u16() {
            401 => "Image service authentication failed",
            403 => "The account does not have access to this image model",
            429 => "Image generation quota or rate limit reached",
            400 => "The image service rejected the request",
            _ => "Image generation failed",
        };
        return Err(ConnectorError::http_operation(
            id,
            "images",
            status.as_u16(),
            message,
        ));
    }
    let response = response
        .json::<Value>()
        .await
        .map_err(|e| ConnectorError::operation(id.clone(), e))?;
    let rows = response["data"]
        .as_array()
        .filter(|data| data.len() == count as usize)
        .ok_or_else(|| ConnectorError::operation(id.clone(), "Incomplete image batch"))?;
    let images = rows
        .iter()
        .map(|row| {
            decode_image(&row["b64_json"]).map_err(|e| ConnectorError::operation(id.clone(), e))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ImageGenerationResult {
        model: model.into(),
        images,
    })
}

pub(crate) fn size(request: &ImageGenerationRequest, flexible: bool) -> String {
    if !request.references.is_empty() && !request.use_requested_size {
        return "auto".into();
    }
    let Some((w, h)) = request.width.zip(request.height) else {
        return "auto".into();
    };
    if flexible
        && w % 16 == 0
        && h % 16 == 0
        && w.max(h) <= 3840
        && w.max(h) <= 3 * w.min(h)
        && (655360..=8294400).contains(&(w * h))
    {
        return format!("{w}x{h}");
    }
    match w.cmp(&h) {
        std::cmp::Ordering::Less => "1024x1536",
        std::cmp::Ordering::Equal => "1024x1024",
        std::cmp::Ordering::Greater => "1536x1024",
    }
    .into()
}

fn decode_image(value: &Value) -> Result<GeneratedImage, BackendError> {
    let raw = value.as_str().unwrap_or_default();
    let encoded = raw
        .strip_prefix("data:image/")
        .and_then(|s| s.split_once(";base64,"))
        .map_or(raw, |(_, data)| data);
    let bytes = STANDARD
        .decode(encoded.trim())
        .map_err(|_| BackendError::new("Invalid image encoding"))?;
    let media_type = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return Err(BackendError::new("Missing or unsupported image data"));
    };
    Ok(GeneratedImage {
        bytes,
        media_type: media_type.into(),
    })
}
