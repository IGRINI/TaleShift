use super::*;
use gml_llm::{GeneratedImage, ImageGenerationRequest, ImageGenerationResult};
use tokio::sync::Semaphore;
use tokio::time::{timeout, Duration};

#[path = "image_api.rs"]
mod image_api;

#[path = "base_portraits.rs"]
mod base_portraits;

#[path = "handouts.rs"]
mod handouts;

#[path = "scene_moments.rs"]
mod scene_moments;

#[path = "travel_portraits.rs"]
mod travel_portraits;

#[path = "atlas_art.rs"]
mod atlas_art;

#[path = "atlas_upload.rs"]
mod atlas_upload;

#[path = "image_progress.rs"]
mod image_progress;

struct GatedImages {
    connector: &'static str,
    started: Arc<Semaphore>,
    release: Arc<Semaphore>,
    bases: AtomicUsize,
    artist: Arc<visual_artist::Artist>,
    prompts: std::sync::Mutex<Vec<String>>,
    last_references: std::sync::Mutex<Vec<gml_llm::ImageReference>>,
    last_requested_size: std::sync::Mutex<Option<(u32, u32)>>,
}

#[async_trait::async_trait]
impl ModelConnector for GatedImages {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor::new(ConnectorId::new(self.connector).unwrap(), "Test pictures")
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
        self.prompts.lock().unwrap().push(req.prompt.clone());
        self.last_references.lock().unwrap().clone_from(&req.references);
        *self.last_requested_size.lock().unwrap() = req
            .width
            .zip(req.height)
            .filter(|_| req.use_requested_size);
        if req.prompt.contains("paper menagerie") {
            self.started.add_permits(1);
            self.release.acquire().await.unwrap().forget();
        }
        if req.prompt.contains("One full-body character reference")
            && req.prompt.contains("indigo scarf")
        {
            self.bases.fetch_add(1, Ordering::SeqCst);
            self.started.add_permits(1);
            self.release.acquire().await.unwrap().forget();
        }
        Ok(ImageGenerationResult {
            model: req.model.clone().unwrap_or_else(|| "test".into()),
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
    image_state_with_binding(tmp, "artist")
}

fn image_state_with_binding(
    tmp: &tempfile::TempDir,
    connector: &str,
) -> (AppState, Arc<GatedImages>) {
    image_state_with_provider(tmp, connector, "xai")
}

fn image_state_with_provider(
    tmp: &tempfile::TempDir,
    connector: &str,
    image_connector: &'static str,
) -> (AppState, Arc<GatedImages>) {
    let mut state = mock_state(tmp);
    let registry = Arc::new(ConnectorRegistry::with_response_language_source(|| {
        "ru".into()
    }));
    let images = Arc::new(GatedImages {
        connector: image_connector,
        started: Arc::new(Semaphore::new(0)),
        release: Arc::new(Semaphore::new(0)),
        bases: AtomicUsize::new(0),
        artist: Arc::default(),
        prompts: Default::default(),
        last_references: Default::default(),
        last_requested_size: Default::default(),
    });
    registry
        .register(Arc::new(visual_artist::ArtistConnector(
            images.artist.clone(),
        )))
        .unwrap();
    registry.register(images.clone()).unwrap();
    state.store = Arc::new(
        DialogStore::with_connectors(
            state.store.db_path().to_owned(),
            registry,
            ModelBinding::new(ConnectorId::new(connector).unwrap(), "test").unwrap(),
            state.config.clone(),
        )
        .unwrap(),
    );
    state
        .settings
        .update(json!({"image_provider": "grok", "image_enabled": true}).as_object());
    (state, images)
}

#[tokio::test]
async fn codex_images_ignore_legacy_chat_model_and_use_oauth() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state_with_provider(&tmp, "artist", "codex");
    let binding = state.store.new_history_binding();
    let (status, body) = post(
        &state,
        "/settings",
        json!({"image_provider":"codex","image_codex_model":"catalog-model"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let settings = image_log(&state, "/settings").await;
    assert!(settings["settings"].get("image_codex_model").is_none());
    assert!(settings["settings_options"].get("default_codex_image_model").is_none());
    let health = image_log(&state, "/sidecar/status").await;
    let component = &health["components"]["image"];
    assert_eq!(component["up"], true);
    assert_eq!(component["provider"], "codex");
    assert_eq!(component["models"], json!(["gpt-image-2"]));
    assert_eq!(component["max_references"], 5);
    let request = json!({
        "prompt":"a quiet tavern", "batch":2, "apply_style":false,
        "references":["iVBORw0KGgo="], "require_references":true,
    });
    let (status, body) = post(&state, "/images/generate", request).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let result: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(result["provider"], "codex");
    assert_eq!(result["model"], "gpt-image-2");
    assert_eq!(result["references_used"], 1);
    assert_eq!(images.last_references.lock().unwrap().len(), 1);
    assert_eq!(result["images"].as_array().unwrap().len(), 2);
    let url = result["images"][0]["url"].as_str().unwrap();
    assert_eq!(get(&state, url).await.1, STUB_PNG);
    assert_eq!(state.store.new_history_binding(), binding);
}

#[tokio::test]
async fn ai_bestiary_creation_returns_before_drawing_every_card_and_fills_a_waiting_encounter() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let (status, response) = post(
        &state,
        "/bestiaries",
        json!({"name":"Menagerie","style_override":"paper menagerie"}),
    )
    .await;
    assert!(status.is_success());
    let book = serde_json::from_slice::<Value>(&response).unwrap()["collection"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, response)=timeout(Duration::from_secs(5),post(&state,"/bestiary/generate",json!({
        "brief":"A marsh populated by curious animals","count":2,"collection_id":book,"connector_id":"artist","model_id":"artist"
    }))).await.expect("card creation must not wait for the image provider");
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&response)
    );
    let created: Value = serde_json::from_slice(&response).unwrap();
    let species = created["creatures"][0]["id"].as_str().unwrap();
    let other = created["creatures"][1]["id"].as_str().unwrap();
    timeout(Duration::from_secs(5), images.started.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let list = format!("/bestiaries/{book}/creatures");
    let cards = image_log(&state, &list).await;
    assert_eq!(cards["creatures"].as_array().unwrap().len(), 2);
    assert!(cards["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["image_status"] == "pending"));

    let (_,response)=post(&state,"/chats",json!({"ruleset_id":"narrative_v1","story_id":"narrative-ferry","activate":true,"connector_id":"artist","model_id":"artist"})).await;
    let chat = serde_json::from_slice::<Value>(&response).unwrap()["chat"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let scope = gml_server::chat_scope_id();
    let mut rt = state.store.load_chat(&scope, &chat).unwrap();
    rt.session.world.spawn_creatures(&json!([
        {"id":"first","template_id":species},{"id":"hidden","template_id":other,"visible":false}
    ]),state.store.as_ref()).unwrap();
    state.store.save_owned(rt).unwrap();
    let visible_first = |v: &Value| {
        v["scene"]["creatures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "first")
            .unwrap()
            .clone()
    };
    assert_eq!(
        visible_first(&image_log(&state, "/state").await)["image_pending"],
        true
    );
    state.resume_bestiary_illustrations();
    images.release.add_permits(2);
    timeout(Duration::from_secs(8), async {
        loop {
            let rows = image_log(&state, &list).await;
            if rows["creatures"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["image"].is_string() && c["image_status"].is_null())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let finished = image_log(&state, "/state").await;
    assert!(!finished["scene"]["creatures"].to_string().contains(other));
    let first = visible_first(&finished);
    assert!(first["image_pending"].is_null());
    let url = first["image"].as_str().unwrap();
    assert!(url.starts_with("/encounter-art/"));
    assert_eq!(get(&state, url).await.1, STUB_PNG);
    let archive = image_log(&state, &format!("/bestiaries/{book}/export")).await;
    assert!(archive["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["image"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/"))));
    assert_eq!(
        images
            .prompts
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.contains("paper menagerie") && s.contains("Physical scale"))
            .count(),
        2
    );
    let prepared_calls = images.artist.prompt_calls.lock().unwrap().len();
    let card = &created["creatures"][0];
    let description = format!(
        "{}. {}",
        card["name"].as_str().unwrap(),
        card["description"].as_str().unwrap()
    );
    images.release.add_permits(1);
    let (status, body) = post(
        &state,
        "/images/generate",
        json!({
            "bestiary_id": book, "bestiary_creature_id": species, "prompt": description
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(
        images.artist.prompt_calls.lock().unwrap().len(),
        prepared_calls
    );
    state.store.set_bestiary_image(species, "").unwrap();
    let loaded = state.store.load_chat(&scope, &chat).unwrap();
    assert_eq!(
        loaded
            .session
            .world
            .local_creatures(true)
            .iter()
            .find(|c| c["id"] == "first")
            .unwrap()["image"],
        url
    );
}

#[tokio::test]
async fn bestiary_redraw_uses_the_selected_books_style_and_leaves_other_draws_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_style":"soft pastels"}).as_object());
    let (status, book) = post(
        &state,
        "/bestiaries",
        json!({
            "name":"Woodland", "description":"", "style_override":"рисунок тушью"
        }),
    )
    .await;
    assert!(status.is_success(), "{}", String::from_utf8_lossy(&book));
    let book: Value = serde_json::from_slice(&book).unwrap();
    let id = book["collection"]["id"].as_str().unwrap();
    assert!(post(
        &state,
        &format!("/bestiaries/{id}/members"),
        json!({"ids":["deer"]})
    )
    .await
    .0
    .is_success());
    state
        .store
        .set_bestiary_member_prompt(id, "deer", "A white stag crossing a frozen river")
        .unwrap();
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .push_back(json!({"prompt":"ink drawing"}));
    let cases = [
        (
            json!({"bestiary_id":id,"bestiary_creature_id":"deer"}),
            StatusCode::OK,
        ),
        (
            json!({"bestiary_id":"default","bestiary_creature_id":"deer"}),
            StatusCode::OK,
        ),
        (json!({}), StatusCode::OK),
        (
            json!({"bestiary_id":id,"bestiary_creature_id":"dragon"}),
            StatusCode::NOT_FOUND,
        ),
        (json!({"bestiary_id":id}), StatusCode::BAD_REQUEST),
    ];
    for (mut request, expected) in cases {
        request["prompt"] = json!("A stag in the woods");
        let (actual, body) = post(&state, "/images/generate", request).await;
        assert_eq!(actual, expected, "{}", String::from_utf8_lossy(&body));
    }
    state
        .store
        .set_bestiary_member_prompt(id, "deer", "")
        .unwrap();
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .push_back(json!({"prompt":"ink drawing"}));
    assert_eq!(
        post(
            &state,
            "/images/generate",
            json!({
                "bestiary_id":id, "bestiary_creature_id":"deer", "prompt":"A stag in the woods"
            })
        )
        .await
        .0,
        StatusCode::OK
    );
    let sent = images.prompts.lock().unwrap();
    assert_eq!(sent.len(), 4);
    let deer = state
        .store
        .bestiary_creature(None, "deer")
        .unwrap()
        .unwrap();
    for i in [0, 1, 3] {
        assert!(sent[i].contains(deer.size.image_scale_hint()));
    }
    assert!(!sent[2].contains(deer.size.image_scale_hint()));
    assert!(sent[0].contains("ink drawing") && !sent[0].contains("soft pastels"));
    assert!(sent[0].contains("frozen river") && !sent[0].contains("in the woods"));
    for prompt in &sent[1..3] {
        assert!(prompt.contains("soft pastels") && !prompt.contains("ink drawing"));
        assert!(prompt.contains("in the woods") && !prompt.contains("frozen river"));
    }
    assert!(sent[3].contains("in the woods") && sent[3].contains("ink drawing"));
}

#[tokio::test]
async fn bestiary_redraw_reuses_prepared_text_across_requests_and_restarts() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_style":"рисунок тушью"}).as_object());
    images.artist.replies.lock().unwrap().extend([
        json!({"prompt":"A white stag in the woods."}),
        json!({"prompt":"black ink drawing"}),
    ]);
    let request = json!({"bestiary_creature_id":"deer","prompt":"Белый олень в лесу"});
    let (first, second) = tokio::join!(
        post(&state, "/images/generate", request.clone()),
        post(&state, "/images/generate", request.clone())
    );
    assert_eq!((first.0, second.0), (StatusCode::OK, StatusCode::OK));
    assert_eq!(images.artist.requests.lock().unwrap().len(), 2);
    let sent = images.prompts.lock().unwrap().clone();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], sent[1]);
    drop(state);

    let (state, images) = image_state(&tmp);
    state.settings.update(
        json!({"image_prompt_binding":{"connector_id":"offline","model_id":"unavailable"}})
            .as_object(),
    );
    assert_eq!(
        post(&state, "/images/generate", request.clone()).await.0,
        StatusCode::OK
    );
    assert!(images.artist.requests.lock().unwrap().is_empty());
    assert!(images.artist.prompt_calls.lock().unwrap().is_empty());
    assert_eq!(images.prompts.lock().unwrap()[0], sent[0]);

    state
        .settings
        .update(json!({"image_style":"акварель","image_prompt_binding":null}).as_object());
    images.artist.replies.lock().unwrap().extend([
        json!({"prompt":"A white stag outlined against green trees."}),
        json!({"prompt":"watercolor"}),
    ]);
    assert_eq!(
        post(&state, "/images/generate", request.clone()).await.0,
        StatusCode::OK
    );
    assert_eq!(images.artist.requests.lock().unwrap().len(), 2);
    assert!(images.prompts.lock().unwrap()[1].contains("watercolor"));
    assert!(images.prompts.lock().unwrap()[1].contains("outlined"));
    let mut edited = request;
    edited["prompt"] = json!("Рыжий олень на снегу");
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .push_back(json!({"prompt":"A red deer in the snow."}));
    assert_eq!(
        post(&state, "/images/generate", edited).await.0,
        StatusCode::OK
    );
    assert_eq!(images.artist.requests.lock().unwrap().len(), 3);
    assert!(images.prompts.lock().unwrap()[2].contains("red deer in the snow"));
}

#[tokio::test]
async fn editing_the_collection_style_prepares_a_new_creature_description() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let mut book = state.store.bestiary_collection("default").unwrap();
    let request =
        json!({"bestiary_id":book.id,"bestiary_creature_id":"deer","prompt":"Олень в лесу"});
    let draw = || post(&state, "/images/generate", request.clone());

    for (style, description) in [
        ("ink drawing", "A stag outlined in fine black strokes."),
        ("watercolor", "A stag formed from translucent washes."),
    ] {
        book.style_override = style.to_owned();
        state.store.update_bestiary_collection(&book).unwrap();
        images
            .artist
            .replies
            .lock()
            .unwrap()
            .push_back(json!({"prompt": description}));
        assert_eq!(draw().await.0, StatusCode::OK);
        assert!(images
            .prompts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(description));
        let calls = images.artist.prompt_calls.lock().unwrap().len();
        assert_eq!(draw().await.0, StatusCode::OK);
        assert_eq!(images.artist.prompt_calls.lock().unwrap().len(), calls);
    }

    state
        .settings
        .update(json!({"image_style":"charcoal"}).as_object());
    let calls = images.artist.prompt_calls.lock().unwrap().len();
    assert_eq!(draw().await.0, StatusCode::OK);
    assert_eq!(images.artist.prompt_calls.lock().unwrap().len(), calls);
    let requests = images.artist.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].to_string().contains("ink drawing"));
    assert!(requests[1].to_string().contains("watercolor"));
}

#[tokio::test]
async fn image_prompt_settings_route_only_preparation_to_the_selected_model() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state_with_binding(&tmp, "xai");
    let binding = json!({"connector_id":"artist","model_id":"prompt-editor"});
    let (status, body) = post(
        &state,
        "/settings",
        json!({
            "image_prompt_binding":binding, "image_prompt_reasoning_effort":"high",
            "compact_reasoning_effort":"none"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let saved = image_log(&state, "/settings").await;
    assert_eq!(saved["settings"]["image_prompt_binding"], binding);
    assert_eq!(saved["settings"]["image_prompt_reasoning_effort"], "high");
    let wrong = json!({"connector_id":"artist","model_id":"not-in-catalog"});
    assert_eq!(
        post(&state, "/settings", json!({"image_prompt_binding":wrong}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .push_back(json!({"prompt":"A blue raven."}));
    let request = json!({"connector_id":"xai","model_id":"test","bestiary_creature_id":"signal_raven","prompt":"Синий ворон"});
    assert_eq!(
        post(&state, "/images/generate", request.clone()).await.0,
        StatusCode::OK
    );
    let calls = images.artist.prompt_calls.lock().unwrap().clone();
    assert!(calls.len() >= 2);
    assert!(calls
        .iter()
        .all(|(model, role, think)| model == "prompt-editor"
            && role == "image_prompt"
            && *think == Some(true)));
    assert!(images.prompts.lock().unwrap()[0].contains("blue raven"));
    assert_eq!(
        post(
            &state,
            "/settings",
            json!({"image_prompt_binding":null,"image_prompt_reasoning_effort":"low"})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        post(&state, "/images/generate", request).await.0,
        StatusCode::OK
    );
    assert_eq!(
        images.artist.prompt_calls.lock().unwrap().len(),
        calls.len()
    );
    assert_eq!(images.prompts.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn scale_comparisons_are_removed_but_a_requested_hand_is_preserved() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    images.artist.replies.lock().unwrap().extend([
        json!({"prompt":"A blue moth small enough to perch on a hand or forearm."}),
        json!({"prompt":"A tiny blue moth."}),
    ]);
    for prompt in [
        "A blue moth small enough to perch on a hand or forearm.",
        "A blue moth resting on an open hand.",
    ] {
        let (status, body) = post(
            &state,
            "/images/generate",
            json!({
                "bestiary_creature_id":"signal_raven","prompt":prompt
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    }
    let sent = images.prompts.lock().unwrap();
    assert!(sent[0].contains("tiny blue moth"));
    assert!(!sent[0].contains("hand") && !sent[0].contains("forearm"));
    assert!(sent[1].contains("resting on an open hand"));
}

#[tokio::test]
async fn catalog_and_world_portraits_take_the_creatures_current_size() {
    use gml_world::bestiary::{BestiaryPack, CreatureSize};
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let habitat = create_saved_world(&state, "Marshes").await;
    let elsewhere = create_saved_world(&state, "Plateau").await;
    let mut wyrm = state
        .store
        .bestiary_creature(None, "dragon")
        .unwrap()
        .unwrap();
    wyrm.id = "leaf_wyrm".into();
    wyrm.size = CreatureSize::Tiny;
    state
        .store
        .import_bestiary(Some(&habitat), &BestiaryPack::new(vec![wyrm.clone()]))
        .unwrap();
    let mut body = json!({"bestiary_creature_id":wyrm.id, "bestiary_world_id":habitat, "prompt":"A green wyrm under a leaf"});
    let draw = |request| post(&state, "/images/generate", request);
    assert_eq!(draw(body.clone()).await.0, StatusCode::OK);
    wyrm.size = CreatureSize::Gargantuan;
    state
        .store
        .update_bestiary_member("default", &wyrm)
        .unwrap();
    body.as_object_mut().unwrap().remove("bestiary_world_id");
    assert_eq!(draw(body.clone()).await.0, StatusCode::OK);
    body["bestiary_world_id"] = json!(elsewhere);
    assert_eq!(draw(body.clone()).await.0, StatusCode::NOT_FOUND);
    body["bestiary_id"] = json!("default");
    assert_eq!(draw(body).await.0, StatusCode::BAD_REQUEST);
    let sent = images.prompts.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert!(sent[0].contains(CreatureSize::Tiny.image_scale_hint()));
    assert!(sent[1].contains(CreatureSize::Gargantuan.image_scale_hint()));
}

#[tokio::test]
async fn architect_portrait_rewrites_the_complete_card_before_calling_the_image_provider() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state_with_binding(&tmp, "xai");
    let world = state
        .world_store
        .create_world(json!({"ruleset_id":"narrative_v1","title":"Арка", "world_lore":{"genre":"киберпанк"}}))
        .unwrap();
    let world_id = world["id"].as_str().unwrap();
    let character = state.character_store.lock().unwrap().create_character("Ива", json!({
        "ruleset_id":"narrative_v1","player_character":{"name":"Ива","pronouns":"F","age":"взрослая","physical_type":"высокая стройная эльфийка",
            "distinctive_features":"Её голос завораживает прохожих.",
            "current_appearance":format!("{}Серебряная заколка. В другой форме вырастают рога.", "Сложное описание. ".repeat(120))}
    }), Some(gml_persistence::CharacterBaseRef {id:world_id.into(), version:1}), None).unwrap();
    let id = character["id"].as_str().unwrap();
    state
        .store
        .set_architect_chat(
            "character",
            id,
            &json!({"model_binding":{"connector_id":"artist","model_id":"artist"}}),
        )
        .unwrap();
    state
        .settings
        .update(json!({"image_style":"рисунок тушью"}).as_object());
    let mut missing_height = visual_artist::profile("A silver hairpin.");
    missing_height.as_object_mut().unwrap().remove("height");
    images.artist.replies.lock().unwrap().extend([
        missing_height,
        visual_artist::profile("Silver hairpin, серые глаза."),
        visual_artist::profile("A silver hairpin holds back straight black hair."),
        json!({"prompt":"ink drawing"}),
    ]);

    let (status, body) = post(
        &state,
        &format!("/characters/{id}/portrait/regenerate"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(
        *images.last_requested_size.lock().unwrap(),
        Some((1536, 1152))
    );
    let sent = images.prompts.lock().unwrap();
    assert_eq!(sent.len(), 1);
    for expected in [
        "ink drawing",
        "pure white background",
        "Setting: cyberpunk",
        "Gender: female",
        "Visible species: elf",
        "Apparent age: adult",
        "Height: tall",
        "Build: slender",
        "silver hairpin",
    ] {
        assert!(sent[0].contains(expected), "{expected} in {}", sent[0]);
    }
    assert!(sent[0].is_ascii());
    let attempts = images.artist.requests.lock().unwrap();
    assert_eq!(attempts.len(), 4);
    let source = attempts[0].to_string();
    assert!(source.contains("Серебряная заколка") && source.contains("киберпанк"));
    assert!(source.contains("code=\\\"en\\\"") && !source.contains("code=\\\"ru\\\""));
    assert!(attempts[1].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .contains("height"));
    assert!(attempts[2].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .contains("non-English"));
}

#[tokio::test]
async fn untranslated_legacy_prompts_never_reach_the_provider_after_exhausting_retries() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    images.artist.replies.lock().unwrap().extend([
        json!({"prompt":"painted hall, 灯笼"}),
        json!({"prompt":"Город ночью"}),
        json!({"prompt":"tall elf, cheveux rouges"}),
    ]);
    let (status, body) = post(
        &state,
        "/images/generate",
        json!({"prompt":"Город","apply_style":false}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(String::from_utf8_lossy(&body).contains("3 attempts"));
    assert_eq!(images.artist.requests.lock().unwrap().len(), 3);
    assert!(images.prompts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_demo_connector_can_prepare_a_first_reference() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state_with_binding(&tmp, "xai");
    let card = state
        .character_store
        .lock()
        .unwrap()
        .create_character(
            "Borin",
            json!({"ruleset_id":"narrative_v1","player_character":{"name":"Borin","background":"a fantasy tavern"}}),
            None,
            None,
        )
        .unwrap();
    let route = format!(
        "/characters/{}/portrait/regenerate",
        card["id"].as_str().unwrap()
    );
    let (status, body) = post(&state, &route, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let sent = images.prompts.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("Setting: medieval fantasy") && sent[0].contains("Build: stocky"));
}

#[tokio::test]
async fn a_world_map_rejects_nonvisual_english_and_has_a_setting_without_character_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    images.artist.replies.lock().unwrap().extend([
        json!({"setting":"steampunk","prompt":"A port whose legend speaks of hidden antlers."}),
        json!({"setting":"steampunk","prompt":"A brass map with rail lines across the port."}),
    ]);
    let (status, body) = post(&state, "/images/generate", json!({
        "world_visual":"map", "setting_context":"Паровые машины", "prompt":"A map of the port", "apply_style":false,
    })).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let sent = images.prompts.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("Setting: steampunk") && sent[0].contains("rail lines"));
    assert!(!sent[0].contains("antlers") && !sent[0].contains("Gender:"));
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
            && entry["prompt"].as_str().is_some_and(|prompt| prompt.contains("indigo scarf"))));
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
