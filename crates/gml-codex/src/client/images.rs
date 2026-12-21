use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use gml_config::{CODEX_IMAGE_MODEL, CODEX_IMAGE_REFERENCES};
use gml_llm::{
    Backend, BackendError, ConnectorError, ConnectorId, GeneratedImage, ImageGenerationRequest,
    ImageGenerationResult, ImageReference,
};
use serde_json::{json, Value};

use super::CodexClient;

impl CodexClient {
    pub(crate) async fn generate_images(
        &self,
        request: &ImageGenerationRequest,
        id: ConnectorId,
    ) -> Result<ImageGenerationResult, ConnectorError> {
        let fail = |error| ConnectorError::operation(id.clone(), error);
        if request.prompt.trim().is_empty()
            || request.count == 0
            || i64::from(request.count) > self.cfg.image_max_batch.max(1)
        {
            return Err(ConnectorError::operation(
                id,
                "Invalid Codex image prompt or batch size",
            ));
        }
        if request.references.len() > CODEX_IMAGE_REFERENCES {
            return Err(ConnectorError::operation(
                id,
                format!("Codex accepts up to {CODEX_IMAGE_REFERENCES} reference images"),
            ));
        }
        let model = request
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .unwrap_or(CODEX_IMAGE_MODEL);
        let references = request
            .references
            .iter()
            .map(reference_url)
            .collect::<Result<Vec<_>, _>>()
            .map_err(fail)?;
        let timeout = Duration::from_secs_f64(self.cfg.image_timeout_seconds.clamp(1.0, 3600.0));
        let images = if model.starts_with("gpt-image-") {
            self.direct_images(request, model, references, timeout, &id)
                .await?
        } else {
            self.set_model(model);
            self.set_reasoning_effort("default");
            let payload = self.image_payload(request, references).map_err(fail)?;
            let mut images = Vec::new();
            for _ in 0..request.count {
                let mut stream = ImageStream::default();
                self.stream_events(&payload, Some(timeout), |event| stream.handle(event))
                    .await
                    .map_err(fail)?;
                images.push(stream.finish(model).map_err(fail)?);
            }
            images
        };
        Ok(ImageGenerationResult {
            model: model.to_owned(),
            images,
        })
    }

    async fn direct_images(
        &self,
        request: &ImageGenerationRequest,
        model: &str,
        references: Vec<String>,
        timeout: Duration,
        id: &ConnectorId,
    ) -> Result<Vec<GeneratedImage>, ConnectorError> {
        let mut body = json!({
            "model": model, "prompt": request.prompt, "quality": "auto",
            "size": size(request, model == CODEX_IMAGE_MODEL),
        });
        if request.count > 1 {
            body["n"] = json!(request.count);
        }
        let operation = if references.is_empty() {
            "generations"
        } else {
            body["images"] = Value::Array(
                references
                    .into_iter()
                    .map(|url| json!({"image_url":url}))
                    .collect(),
            );
            "edits"
        };
        let base = self.cfg.codex_base_url.trim_end_matches('/');
        let headers = self
            .auth_headers(false, false)
            .await
            .map_err(|e| ConnectorError::operation(id.clone(), e))?;
        let response = self
            .http
            .post(format!("{base}/images/{operation}"))
            .headers(headers)
            .timeout(timeout)
            .json(&body)
            .send()
            .await
            .map_err(|e| ConnectorError::operation(id.clone(), e))?;
        let status = response.status();
        if !status.is_success() {
            let error = response.json::<Value>().await.unwrap_or_default();
            let message = error
                .pointer("/error/message")
                .or_else(|| error.get("detail"))
                .and_then(Value::as_str)
                .unwrap_or("Codex image request failed");
            return Err(ConnectorError::http_operation(
                id.clone(),
                operation,
                status.as_u16(),
                message.chars().take(500).collect::<String>(),
            ));
        }
        let response = response
            .json::<Value>()
            .await
            .map_err(|e| ConnectorError::operation(id.clone(), e))?;
        let rows = response["data"]
            .as_array()
            .filter(|data| data.len() == request.count as usize)
            .ok_or_else(|| {
                ConnectorError::operation(id.clone(), "Codex returned an incomplete image batch")
            })?;
        rows.iter()
            .map(|row| {
                decode_image(&row["b64_json"]).map_err(|e| ConnectorError::operation(id.clone(), e))
            })
            .collect()
    }

    fn image_payload(
        &self,
        request: &ImageGenerationRequest,
        references: Vec<String>,
    ) -> Result<Value, BackendError> {
        let instructions =
            gml_prompts::render_prompt(gml_prompts::PromptId::CodexImageGeneration, json!({}))
                .map_err(BackendError::new)?;
        let mut content = vec![json!({"type":"text","text":request.prompt})];
        content.extend(
            references
                .into_iter()
                .map(|url| json!({"type":"image_url","image_url":url})),
        );
        let messages = json!([
            {"role":"system","content":instructions},
            {"role":"user","content":content}
        ]);
        let tools =
            json!([{"type":"image_generation","output_format":"png","size":size(request, false)}]);
        let mut payload = self.payload(
            &messages,
            Some(&tools),
            Some(false),
            false,
            gml_config::Role::ImagePrompt.as_str(),
        );
        let fields = payload
            .as_object_mut()
            .expect("Responses payload is an object");
        fields.remove("max_output_tokens");
        fields.remove("text");
        fields.insert("tool_choice".into(), json!("required"));
        fields.insert("parallel_tool_calls".into(), json!(false));
        Ok(payload)
    }
}

fn size(request: &ImageGenerationRequest, flexible: bool) -> String {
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

fn reference_url(reference: &ImageReference) -> Result<String, BackendError> {
    let mime = match reference.media_type.as_str() {
        "image/jpg" => "image/jpeg",
        mime @ ("image/png" | "image/jpeg" | "image/webp") => mime,
        _ => return Err(BackendError::new("Unsupported Codex reference image type")),
    };
    Ok(format!(
        "data:{mime};base64,{}",
        STANDARD.encode(&reference.bytes)
    ))
}

fn decode_image(value: &Value) -> Result<GeneratedImage, BackendError> {
    let raw = value.as_str().unwrap_or_default();
    let encoded = raw
        .strip_prefix("data:image/")
        .and_then(|s| s.split_once(";base64,"))
        .map_or(raw, |(_, data)| data);
    let bytes = STANDARD
        .decode(encoded.trim())
        .map_err(|_| BackendError::new("Invalid Codex image encoding"))?;
    let media_type = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return Err(BackendError::new("Missing or unsupported Codex image data"));
    };
    Ok(GeneratedImage {
        bytes,
        media_type: media_type.into(),
    })
}

#[derive(Default)]
struct ImageStream {
    image: Option<GeneratedImage>,
    completed: bool,
}

impl ImageStream {
    fn handle(&mut self, event: &Value) -> Result<bool, BackendError> {
        match event["type"].as_str() {
            Some("response.output_item.done") => self.item(&event["item"])?,
            Some("response.completed") => {
                if let Some(items) = event["response"]["output"].as_array() {
                    for item in items {
                        self.item(item)?;
                    }
                }
                self.completed = true;
            }
            Some("response.failed" | "response.incomplete" | "error") => {
                return Err(BackendError::new(crate::stream::event_error_message(event)));
            }
            _ => {}
        }
        Ok(self.completed)
    }

    fn item(&mut self, item: &Value) -> Result<(), BackendError> {
        if item["type"] == "image_generation_call"
            && self.image.is_none()
            && item["status"] != "failed"
            && item["result"].is_string()
        {
            self.image = Some(decode_image(&item["result"])?);
        }
        Ok(())
    }

    fn finish(self, model: &str) -> Result<GeneratedImage, BackendError> {
        if !self.completed {
            return Err(BackendError::new(
                "Codex image stream ended before completion",
            ));
        }
        self.image.ok_or_else(|| BackendError::new(format!(
            "Codex model {model} returned no image. Check image_generation support or select {CODEX_IMAGE_MODEL}."
        )))
    }
}
