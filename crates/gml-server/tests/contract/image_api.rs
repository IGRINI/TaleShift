use super::*;
use gml_llm::image_api::{ImageApi, KeySource};
use std::sync::atomic::AtomicBool;

#[derive(Default)]
struct KeyImages(AtomicBool);

#[async_trait::async_trait]
impl ImageApi for KeyImages {
    fn key_source(&self) -> KeySource {
        if self.0.load(Ordering::SeqCst) {
            KeySource::File
        } else {
            KeySource::Missing
        }
    }

    fn set_key(&self, key: Option<&str>) -> Result<(), ConnectorError> {
        if let Some(key) = key {
            assert_eq!(key, "fixture-only");
        }
        self.0.store(key.is_some(), Ordering::SeqCst);
        Ok(())
    }

    async fn generate_images(
        &self,
        request: &ImageGenerationRequest,
    ) -> Result<ImageGenerationResult, ConnectorError> {
        if !self.0.load(Ordering::SeqCst) {
            return Err(ConnectorError::http_operation(
                ConnectorId::new("openai-images").unwrap(),
                "images",
                401,
                "API key required",
            ));
        }
        assert_eq!(request.model.as_deref(), Some("gpt-image-1.5"));
        assert_eq!(request.references.len(), 6);
        Ok(ImageGenerationResult {
            model: request.model.clone().unwrap(),
            images: vec![GeneratedImage {
                bytes: STUB_PNG.to_vec(),
                media_type: "image/png".into(),
            }],
        })
    }
}

async fn update_key(state: &AppState, update: Value) -> Value {
    let resp = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/images/openai/key")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&update).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn api_key_and_oauth_are_isolated_and_the_secret_never_round_trips() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut state, oauth) = image_state_with_provider(&tmp, "artist", "codex");
    state.image_api = Some(Arc::new(KeyImages::default()));
    let (status, _) = post(
        &state,
        "/settings",
        json!({
            "image_provider":"openai", "image_openai_model":"gpt-image-1.5"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        image_log(&state, "/sidecar/status").await["components"]["image"]["up"],
        false
    );
    let result = update_key(&state, json!({"action":"save","api_key":"fixture-only"})).await;
    assert_eq!(result, json!({"ok":true,"source":"file"}));
    assert_eq!(image_log(&state, "/images/openai/key").await, result);
    assert!(!image_log(&state, "/settings")
        .await
        .to_string()
        .contains("fixture-only"));
    let health = image_log(&state, "/sidecar/status").await;
    let component = &health["components"]["image"];
    assert_eq!(component["up"], true);
    assert_eq!(component["max_references"], 16);
    assert_eq!(component["models"], json!(["gpt-image-1.5"]));
    let payload = json!({
        "prompt":"a quiet tavern","apply_style":false,
        "references":vec!["iVBORw0KGgo=";6],"require_references":true,
    });
    let (status, bytes) = post(&state, "/images/generate", payload.clone()).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let result: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(result["provider"], "openai");
    assert_eq!(result["model"], "gpt-image-1.5");
    assert_eq!(result["references_used"], 6);
    let result = update_key(&state, json!({"action":"remove"})).await;
    assert_eq!(result, json!({"ok":true,"source":"missing"}));
    assert_eq!(
        post(&state, "/images/generate", payload).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert!(oauth.prompts.lock().unwrap().is_empty());
}
