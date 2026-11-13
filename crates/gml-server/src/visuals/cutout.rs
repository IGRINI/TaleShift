//! Cutting a drawn figure out of its background through the sidecar.

use axum::http::StatusCode;
use serde_json::Value;

use super::super::{safe_dialog_visual_url, AppState, ImageServiceError};

/// A transparent sprite stored by the sidecar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cutout {
    pub url: String,
    pub width: u32,
    pub height: u32,
    /// `comfy`, `model` or `fallback`: which matte produced the alpha channel.
    pub method: String,
}

fn unavailable(message: impl Into<String>) -> ImageServiceError {
    ImageServiceError::new(StatusCode::SERVICE_UNAVAILABLE, message)
}

/// Whether sprites can be cut out on this installation at all.
pub(crate) fn available(state: &AppState) -> bool {
    state
        .sidecar
        .as_ref()
        .is_some_and(|sidecar| sidecar.cutout_available())
}

pub(crate) async fn cutout_image(
    state: &AppState,
    bytes: Vec<u8>,
) -> Result<Cutout, ImageServiceError> {
    let Some(sidecar) = &state.sidecar else {
        return Err(unavailable("sidecar manager is not attached"));
    };
    if !sidecar.cutout_available() {
        return Err(unavailable(
            "Sprite cutout needs the managed Python runtime. Run setup.cmd first.",
        ));
    }
    sidecar.set_env(gml_audio::sidecar::CUTOUT_ENABLED_ENV, "1");
    sidecar
        .ensure_started(true)
        .await
        .map_err(|error| unavailable(format!("sprite cutout sidecar unavailable: {error}")))?;

    let url = format!("{}/images/cutout", state.config.infer_base_url);
    let timeout = std::time::Duration::from_secs_f64(state.config.image_timeout_seconds + 10.0);
    let response = state
        .http
        .post(url)
        .timeout(timeout)
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
        .body(bytes)
        .send()
        .await
        .map_err(|error| unavailable(format!("sprite cutout request failed: {error}")))?;
    let status =
        StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let body = response.text().await.map_err(|error| {
        ImageServiceError::new(
            StatusCode::BAD_GATEWAY,
            format!("sprite cutout response read failed: {error}"),
        )
    })?;
    let value: Value = serde_json::from_str(&body).map_err(|error| {
        ImageServiceError::new(
            StatusCode::BAD_GATEWAY,
            format!("invalid sprite cutout response: {error}"),
        )
    })?;
    if !status.is_success() {
        let message = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("sprite cutout failed");
        return Err(ImageServiceError::new(status, message));
    }
    parse_cutout(&value)
}

fn parse_cutout(value: &Value) -> Result<Cutout, ImageServiceError> {
    let bad = |message: &str| ImageServiceError::new(StatusCode::BAD_GATEWAY, message.to_string());
    let image = value
        .get("images")
        .and_then(Value::as_array)
        .and_then(|images| images.first())
        .ok_or_else(|| bad("sprite cutout returned no image"))?;
    let url = image
        .get("url")
        .and_then(Value::as_str)
        .and_then(safe_dialog_visual_url)
        .ok_or_else(|| bad("sprite cutout returned an unsafe image URL"))?;
    let dimension = |key: &str| {
        image
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(0)
    };
    Ok(Cutout {
        url,
        width: dimension("width"),
        height: dimension("height"),
        method: value
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_cutout_response_becomes_a_checked_sprite_reference() {
        let cutout = parse_cutout(&json!({
            "ok": true,
            "method": "comfy",
            "images": [{"url": "/image-files/abc/sprite_0.png", "width": 412, "height": 1180}],
        }))
        .unwrap();
        assert_eq!(cutout.url, "/image-files/abc/sprite_0.png");
        assert_eq!((cutout.width, cutout.height), (412, 1180));
        assert_eq!(cutout.method, "comfy");
    }

    #[test]
    fn unsafe_or_missing_images_are_rejected() {
        for body in [
            json!({"images": []}),
            json!({"images": [{"url": "http://evil.example/a.png"}]}),
            json!({"images": [{"url": "/image-files/../../secret"}]}),
            json!({}),
        ] {
            assert!(parse_cutout(&body).is_err(), "{body}");
        }
    }
}
