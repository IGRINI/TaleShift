use axum::http::StatusCode;
use serde_json::Value;

use super::inputs::ReferenceAttempt;
use crate::ImageServiceError;

fn invalid(message: impl std::fmt::Display) -> ImageServiceError {
    ImageServiceError::new(
        StatusCode::BAD_GATEWAY,
        format!("image sidecar progress: {message}"),
    )
}

async fn event(
    line: &[u8],
    attempt: Option<&ReferenceAttempt>,
) -> Result<Option<Value>, ImageServiceError> {
    let mut event: Value = serde_json::from_slice(line).map_err(invalid)?;
    match event["type"].as_str() {
        Some("stage") => {
            let name = event["name"]
                .as_str()
                .ok_or_else(|| invalid("missing stage"))?;
            super::stage(name);
            Ok(None)
        }
        Some("prepared_references") => {
            if let Some(attempt) = attempt {
                attempt.prepared(&event["images"]).await;
            }
            Ok(None)
        }
        Some("result") if event["result"].is_object() => Ok(Some(event["result"].take())),
        Some("error") => {
            let status = event["status"]
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .and_then(|n| StatusCode::from_u16(n).ok())
                .unwrap_or(StatusCode::BAD_GATEWAY);
            Err(ImageServiceError::new(
                status,
                event["error"].as_str().unwrap_or("image generation failed"),
            ))
        }
        _ => Err(invalid("unexpected event")),
    }
}

async fn read_progress(
    mut response: reqwest::Response,
    attempt: Option<&ReferenceAttempt>,
) -> Result<Value, ImageServiceError> {
    let mut tail = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(invalid)? {
        for part in chunk.split_inclusive(|b| *b == b'\n') {
            tail.extend_from_slice(part);
            if tail.last() == Some(&b'\n') {
                if let Some(result) = event(&std::mem::take(&mut tail), attempt).await? {
                    return Ok(result);
                }
            }
        }
    }
    if !tail.is_empty() {
        if let Some(result) = event(&tail, attempt).await? {
            return Ok(result);
        }
    }
    Err(invalid("stream ended before the image result"))
}

pub(crate) async fn sidecar_response(
    response: reqwest::Response,
    attempt: Option<&ReferenceAttempt>,
) -> Result<Value, ImageServiceError> {
    let status = response.status();
    if status.is_success()
        && response
            .headers()
            .get("Content-Type")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|s| s.starts_with("application/x-ndjson"))
    {
        return read_progress(response, attempt).await;
    }
    let body = response.text().await.map_err(|error| {
        ImageServiceError::new(
            StatusCode::BAD_GATEWAY,
            format!("image sidecar response read failed: {error}"),
        )
    })?;
    let value: Value = serde_json::from_str(&body).map_err(|error| {
        ImageServiceError::new(
            StatusCode::BAD_GATEWAY,
            format!("invalid image sidecar response: {error}"),
        )
    })?;
    if !status.is_success() {
        return Err(ImageServiceError::new(
            status,
            crate::image_provider_message(&value, &body),
        ));
    }
    Ok(value)
}
