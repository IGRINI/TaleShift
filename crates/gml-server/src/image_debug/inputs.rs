use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use gml_config::RuntimeSettings;
use gml_llm::ImageReference;
use gml_persistence::DialogStore;
use serde_json::Value;

use super::{progress, write};
use crate::AppState;

pub(crate) struct ReferenceAttempt {
    store: Arc<DialogStore>,
    settings: Arc<RuntimeSettings>,
    id: i64,
    number: u32,
    count: usize,
}

pub(crate) async fn capture(
    app: &AppState,
    provider: &str,
    images: &[ImageReference],
) -> Option<ReferenceAttempt> {
    if !app.settings.image_debug_enabled(None) {
        return None;
    }
    let (id, number) = progress::next_provider_attempt()?;
    if images.is_empty() {
        return None;
    }
    let count = images.len();
    let images = images.to_vec();
    let provider = provider.to_owned();
    let recorded = write(&app.store, move |store| {
        store.record_image_log_inputs(id, number, &provider, &images)
    })
    .await?;
    if !recorded {
        return None;
    }
    progress::changed();
    Some(ReferenceAttempt {
        store: app.store.clone(),
        settings: app.settings.clone(),
        id,
        number,
        count,
    })
}

impl ReferenceAttempt {
    pub(super) async fn prepared(&self, images: &Value) {
        if !self.settings.image_debug_enabled(None) {
            return;
        }
        let Some(items) = images
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= self.count)
        else {
            return;
        };
        let images = items
            .iter()
            .map(|value| {
                if value.is_null() {
                    return Some(None);
                }
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(value.as_str()?)
                    .ok()?;
                (crate::image_extension_from_bytes(&bytes) == Some("png")).then_some(Some(bytes))
            })
            .collect::<Option<Vec<_>>>();
        if let Some(images) = images {
            let (id, number) = (self.id, self.number);
            write(&self.store, move |store| {
                store.record_prepared_image_inputs(id, number, &images)
            })
            .await;
            progress::changed();
        }
    }
}

pub(crate) async fn get(State(app): State<AppState>, Path(digest): Path<String>) -> Response {
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tokio::task::spawn_blocking(move || app.store.image_log_reference(&digest)).await {
        Ok(Ok(Some((mime, bytes))))
            if matches!(mime.as_str(), "image/png" | "image/jpeg" | "image/webp") =>
        {
            (
                [
                    (header::CONTENT_TYPE, mime.as_str()),
                    (header::CACHE_CONTROL, "private, no-store"),
                    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                ],
                bytes,
            )
                .into_response()
        }
        Ok(Ok(_)) => StatusCode::NOT_FOUND.into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_config::Config;
    use gml_mock::MockClient;
    use serde_json::json;

    #[tokio::test]
    async fn sidecar_records_prepared_images_before_an_error_and_accepts_older_streams() {
        let tmp = tempfile::tempdir().unwrap();
        let config = Arc::new(Config::from_env());
        let settings = Arc::new(RuntimeSettings::new(
            &config,
            tmp.path().join("settings.json"),
        ));
        settings.update(json!({"image_debug":true}).as_object());
        let store = Arc::new(
            DialogStore::new(
                tmp.path().join("debug.sqlite").to_string_lossy(),
                Arc::new(|| Arc::new(MockClient::new())),
                config,
            )
            .unwrap(),
        );
        let source = [ImageReference {
            bytes: b"\xff\xd8\xffsource".to_vec(),
            media_type: "image/jpeg".into(),
        }];
        let prepared = b"\x89PNG\r\n\x1a\nprocessed";
        let id = store
            .append_image_log_entry(&json!({"status":"sent"}))
            .unwrap();
        let report = json!({"type":"prepared_references","images":[base64::engine::general_purpose::STANDARD.encode(prepared)]});
        let error = json!({"type":"error","status":503,"error":"comfy unavailable"});
        let result = json!({"type":"result","result":{"ok":true}});
        let response = |lines: &[Value]| {
            let data = lines
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            reqwest::Response::from(
                axum::http::Response::builder()
                    .header(header::CONTENT_TYPE, "application/x-ndjson")
                    .body(data)
                    .unwrap(),
            )
        };
        let mut attempt = ReferenceAttempt {
            store: store.clone(),
            settings,
            id,
            number: 1,
            count: 1,
        };
        assert!(store
            .record_image_log_inputs(id, 1, "local", &source)
            .unwrap());
        let failed =
            super::super::sidecar_response(response(&[report, error]), Some(&attempt)).await;
        assert_eq!(failed.unwrap_err().status, StatusCode::SERVICE_UNAVAILABLE);
        attempt.number = 2;
        assert!(store
            .record_image_log_inputs(id, 2, "local", &source)
            .unwrap());
        assert_eq!(
            super::super::sidecar_response(response(&[result]), Some(&attempt))
                .await
                .unwrap()["ok"],
            true
        );
        let entries = store.image_log_entries(None, 1).unwrap();
        let groups = entries[0]["reference_attempts"].as_array().unwrap();
        let url = groups[0]["prepared_urls"][0].as_str().unwrap();
        let digest = url.strip_prefix("/images/debug/references/").unwrap();
        assert_eq!(
            store.image_log_reference(digest).unwrap().unwrap(),
            ("image/png".into(), prepared.to_vec())
        );
        assert!(groups[1].get("prepared_urls").is_none());
    }
}
