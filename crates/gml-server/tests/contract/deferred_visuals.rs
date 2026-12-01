use super::*;
use gml_llm::{GeneratedImage, ImageGenerationRequest, ImageGenerationResult};
use tokio::sync::Semaphore;
use tokio::time::{timeout, Duration};

struct GatedImages {
    started: Arc<Semaphore>,
    release: Arc<Semaphore>,
    bases: AtomicUsize,
}

#[async_trait::async_trait]
impl ModelConnector for GatedImages {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor::new(ConnectorId::new("xai").unwrap(), "Test pictures")
            .unwrap()
            .with_capability(ConnectorCapability::ImageGeneration)
    }

    fn default_model_id(&self) -> String {
        "test".into()
    }

    async fn list_models(&self) -> Result<Vec<ModelDescriptor>, ConnectorError> {
        Ok(vec![ModelDescriptor::new("test", "Test")?])
    }

    fn create_backend(&self, _: &str) -> Arc<dyn Backend> {
        Arc::new(MockClient::new())
    }

    async fn generate_images(
        &self,
        req: &ImageGenerationRequest,
    ) -> Result<ImageGenerationResult, ConnectorError> {
        if req.prompt.contains("One full-body character reference")
            && req.prompt.contains("indigo scarf")
        {
            self.bases.fetch_add(1, Ordering::SeqCst);
            self.started.add_permits(1);
            self.release.acquire().await.unwrap().forget();
        }
        Ok(ImageGenerationResult {
            model: "test".into(),
            images: vec![
                GeneratedImage {
                    bytes: STUB_PNG.to_vec(),
                    media_type: "image/png".into(),
                };
                req.count as usize
            ],
        })
    }
}

fn image_state(tmp: &tempfile::TempDir) -> (AppState, Arc<GatedImages>) {
    let mut state = mock_state(tmp);
    let registry = Arc::new(ConnectorRegistry::new());
    let images = Arc::new(GatedImages {
        started: Arc::new(Semaphore::new(0)),
        release: Arc::new(Semaphore::new(0)),
        bases: AtomicUsize::new(0),
    });
    registry.register(Arc::new(SpeechMockConnector)).unwrap();
    registry.register(images.clone()).unwrap();
    state.store = Arc::new(
        DialogStore::with_connectors(
            state.store.db_path().to_owned(),
            registry,
            ModelBinding::new(ConnectorId::new("mock").unwrap(), "mock").unwrap(),
            state.config.clone(),
        )
        .unwrap(),
    );
    state
        .settings
        .update(json!({"image_provider": "grok", "image_enabled": true}).as_object());
    (state, images)
}

async fn image_log(state: &AppState, url: &str) -> Value {
    let (status, body) = get(state, url).await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn image_log_keeps_prompts_and_batch_files_across_restart_only_while_enabled() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = image_state(&tmp);
    let request = json!({"prompt": "a quiet tavern", "batch": 2, "apply_style": false});
    assert_eq!(
        post(&state, "/images/generate", request.clone()).await.0,
        StatusCode::OK
    );
    assert_eq!(
        image_log(&state, "/images/debug").await["entries"],
        json!([])
    );

    state
        .settings
        .update(json!({"image_debug": true}).as_object());
    let (status, result) = post(&state, "/images/generate", request).await;
    assert_eq!(status, StatusCode::OK);
    let result: Value = serde_json::from_slice(&result).unwrap();
    let urls: Vec<_> = result["images"]
        .as_array()
        .unwrap()
        .iter()
        .map(|image| image["url"].clone())
        .collect();
    assert_eq!(urls.len(), 2);

    state
        .settings
        .update(json!({"image_provider": "local"}).as_object());
    let (status, _) = post(
        &state,
        "/images/generate",
        json!({"prompt": "a snowy hill"}),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    drop(state);

    let reopened = mock_state(&tmp);
    let page = image_log(&reopened, "/images/debug").await;
    assert_eq!(page["entries"].as_array().unwrap().len(), 2);
    let failed = &page["entries"][0];
    assert_eq!(failed["status"], "error");
    assert_eq!(failed["http_status"], 503);
    assert!(failed["prompt"].as_str().unwrap().contains("a snowy hill"));
    let done = &page["entries"][1];
    assert_eq!(done["status"], "ok");
    assert!(done["prompt"].as_str().unwrap().contains("a quiet tavern"));
    assert_eq!(done["images"], 2);
    assert_eq!(done["image_urls"], json!(urls));
    for url in &urls {
        let (status, bytes) = get(&reopened, url.as_str().unwrap()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bytes, STUB_PNG);
    }

    reopened
        .settings
        .update(json!({"image_debug": false}).as_object());
    post(&reopened, "/images/generate", json!({"prompt": "unlogged"})).await;
    assert_eq!(
        image_log(&reopened, "/images/debug").await["entries"],
        page["entries"]
    );
    assert_eq!(
        post(&reopened, "/images/debug/clear", json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(
        image_log(&mock_state(&tmp), "/images/debug").await["entries"],
        json!([])
    );
}

#[tokio::test]
async fn image_log_pages_older_requests_and_ignores_a_completion_after_clear() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let sent = json!({"status": "sent", "prompt": "pending"});
    let first = state.store.append_image_log_entry(&sent).unwrap();
    for _ in 0..40 {
        state
            .store
            .append_image_log_entry(&json!({"status": "check", "score": 8}))
            .unwrap();
    }
    let page = image_log(&state, "/images/debug").await;
    assert_eq!(page["entries"].as_array().unwrap().len(), 40);
    let before = page["next_before"].as_i64().unwrap();
    let older = image_log(&state, &format!("/images/debug?before={before}")).await;
    assert_eq!(
        older["entries"],
        json!([{"id": first, "status": "sent", "prompt": "pending"}])
    );
    assert!(older["next_before"].is_null());

    post(&state, "/images/debug/clear", json!({})).await;
    let next = state.store.append_image_log_entry(&sent).unwrap();
    assert!(next > before);
    state
        .store
        .finish_image_log_entry(first, &json!({"status": "ok"}))
        .unwrap();
    assert_eq!(
        image_log(&state, "/images/debug").await["entries"],
        json!([{"id": next, "status": "sent", "prompt": "pending"}])
    );
}

#[tokio::test]
async fn turn_receipt_and_next_turn_do_not_wait_for_the_gated_image() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_debug": true}).as_object());
    get(&state, "/state").await;
    let id = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &id).unwrap();
    rt.session.world.player_character =
        gml_world::PlayerCharacter::for_locale(gml_types::ContentLocale::English);
    rt.session.world.player_character.name = "Iris".into();
    rt.session.world.player_character.current_appearance = "indigo scarf".into();
    state.store.save_owned(rt).unwrap();
    let request = "indigo-reference-turn";
    let duration = Duration::from_secs(8);
    let (_, first) = timeout(
        duration,
        post_turn_request(&state, "Wait here.", Some(request)),
    )
    .await
    .expect("a paused image must not hold the terminal response");
    assert_successful_done(&first);
    timeout(duration, images.started.acquire())
        .await
        .expect("image started")
        .unwrap()
        .forget();
    let page = image_log(&state, "/images/debug").await;
    assert!(page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["status"] == "running"
            && entry["prompt"].as_str().unwrap().contains("indigo scarf")));
    let (_, replay) = timeout(
        duration,
        post_turn_request(&state, "Wait here.", Some(request)),
    )
    .await
    .unwrap();
    assert!(replay.contains(r#""replayed":true"#), "{replay}");
    let (_, second) = timeout(
        duration,
        post_turn_request(&state, "Look around.", Some("indigo-next-turn")),
    )
    .await
    .expect("the image must not hold the chat lock");
    assert_successful_done(&second);
    let (_, body) = get(&state, "/state").await;
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["visuals"]["pending"],
        true
    );
    assert_eq!(images.bases.load(Ordering::SeqCst), 1);
    let (_, edit) = timeout(
        duration,
        post(
            &state,
            "/turn",
            json!({
                "chat_id": id, "text":"Take a different path.", "request_id":"replacement-turn",
                "history":{"kind":"edit", "turn":1}
            }),
        ),
    )
    .await
    .expect("editing a committed turn must not wait on its obsolete picture");
    assert_successful_done(&String::from_utf8(edit).unwrap());
    images.release.add_permits(1);
    timeout(duration, images.started.acquire())
        .await
        .expect("replacement generation started")
        .unwrap()
        .forget();
    let edited = state.store.load_chat("shared", &id).unwrap();
    assert!(
        !edited.visual_assets.characters.contains_key("player"),
        "a superseded result must not alter the replacement history"
    );
    images.release.add_permits(1);
    timeout(duration, async {
        loop {
            let (_, body) = get(&state, "/state").await;
            if serde_json::from_slice::<Value>(&body).unwrap()["visuals"]["pending"] == false {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("workers drained");
    let rt = state.store.load_chat("shared", &id).unwrap();
    assert!(rt.visual_assets.characters["player"].has_neutral_base());
    assert_eq!(rt.turn_count, 1);
    let page = image_log(&state, "/images/debug").await;
    assert!(page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |entry| entry["prompt"].as_str().unwrap().contains("indigo scarf")
                && entry["image_urls"]
                    .as_array()
                    .is_some_and(|urls| !urls.is_empty())
        ));
}
