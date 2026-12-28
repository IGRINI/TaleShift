use super::*;
use gml_persistence::DialogVisualAsset;

async fn request_handout(
    state: &AppState,
    images: &GatedImages,
    kind: &str,
    title: &str,
    details: &str,
) {
    get(state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    let world = &mut rt.session.world;
    world.scene.present_npcs.clear();
    world.story_brief = "GM-only cellar underneath the mill".into();
    rt.visual_assets.locations.insert(
        world.scene.location_id.clone(),
        DialogVisualAsset {
            url: "/image-files/old/place.png".into(),
            ..Default::default()
        },
    );
    rt.visual_assets.characters.insert(
        "player".into(),
        DialogVisualAsset {
            url: "/image-files/old/hero.png".into(),
            base: "/image-files/old/base.png".into(),
            neutral_base: true,
            ..Default::default()
        },
    );
    state.store.save_owned(rt).unwrap();
    images
        .artist
        .gm_calls
        .lock()
        .unwrap()
        .push_back(gml_types::ParsedCall::new(
            "show_illustration",
            json!({"kind":kind, "title":title, "visible_details":details})
                .as_object()
                .unwrap()
                .clone(),
            "show-handout",
        ));
    let (_, turn) = timeout(
        Duration::from_secs(8),
        post_turn_request(
            state,
            &format!("[Покажи {title}]"),
            Some("show-handout-turn"),
        ),
    )
    .await
    .expect("turn must commit before the image is ready");
    assert_successful_done(&turn);
}

async fn saved_picture(state: &AppState) -> Value {
    let transcript = image_log(state, "/transcript").await;
    let events = transcript["events"].as_array().unwrap();
    let pictures: Vec<_> = events
        .iter()
        .filter(|event| event["kind"] == "illustration")
        .collect();
    assert_eq!(pictures.len(), 1);
    assert_eq!(pictures[0]["turn"], 1);
    pictures[0]["data"].clone()
}

async fn wait_for_picture(state: &AppState, status: &str) -> Value {
    timeout(Duration::from_secs(8), async {
        loop {
            let current = image_log(state, "/state").await;
            let picture = &current["visuals"]["pictures"][0];
            if matches!(picture["status"].as_str(), Some("ready" | "failed")) {
                assert_eq!(picture["status"], status, "{picture}");
                return picture.clone();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("picture status updated")
}

#[tokio::test]
async fn a_local_plan_is_drawn_inline_without_a_portrait_and_redrawn_from_the_original_layout() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state.settings.update(json!({"image_style":""}).as_object());
    let (started, writing) = tokio::sync::oneshot::channel();
    let (release, gate) = tokio::sync::oneshot::channel();
    *images.artist.hold_write.lock().unwrap() = Some((started, gate));
    images.artist.replies.lock().unwrap().push_back(json!({
        "setting":"medieval fantasy","prompt":"A stone bridge west of a watermill."
    }));
    request_handout(
        &state,
        &images,
        "map",
        "план местности",
        "Мост к западу от мельницы.",
    )
    .await;
    timeout(Duration::from_secs(5), writing)
        .await
        .unwrap()
        .unwrap();
    let pending = saved_picture(&state).await;
    assert_eq!(pending["status"], "pending");
    assert_eq!(pending["name"], "план местности");
    assert_eq!(pending["handout_kind"], "map");
    assert!(pending.get("character_id").is_none());
    assert_eq!(pending["image_url"], "");
    let (_, second) = post_turn_request(&state, "Жду.", Some("later-turn")).await;
    assert_successful_done(&second);
    release.send(()).unwrap();
    let status = wait_for_picture(&state, "ready").await;
    let ready = saved_picture(&state).await;
    assert_eq!(status["id"], pending["id"]);
    assert_eq!(ready["status"], "ready");
    assert_eq!(ready["image_url"], status["url"]);
    assert_eq!(
        get(&state, ready["image_url"].as_str().unwrap()).await.1,
        STUB_PNG
    );
    let request = images.artist.requests.lock().unwrap()[0].clone();
    let user = request
        .as_array()
        .unwrap()
        .iter()
        .find(|msg| msg["role"] == "user")
        .unwrap();
    let brief: Value = serde_json::from_str(user["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        brief["source"]["visible_details"], "Мост к западу от мельницы.",
        "{brief}"
    );
    assert!(!brief.to_string().contains("GM-only cellar"));
    let (code, body) = post(
        &state,
        "/visuals/regenerate",
        json!({
            "kind":"illustration", "key":pending["id"]
        }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let fresh = serde_json::from_slice::<Value>(&body).unwrap()["illustration"].clone();
    assert_eq!(fresh["id"], pending["id"]);
    assert_ne!(fresh["image_url"], ready["image_url"]);
    assert_eq!(saved_picture(&state).await, fresh);
    assert!(images.last_references.lock().unwrap().is_empty());
    assert_eq!(
        *images.last_requested_size.lock().unwrap(),
        Some((1536, 1024))
    );
    let prompts = images.prompts.lock().unwrap();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[0], prompts[1]);
    assert!(prompts[0].contains("top-down map"));
    assert!(prompts[0].contains("bridge west of a watermill"));
}

#[tokio::test]
async fn a_failed_document_can_be_retried_in_the_same_message() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .extend([json!({}), json!({}), json!({})]);
    request_handout(
        &state,
        &images,
        "document",
        "письмо",
        "Лист с красной печатью.",
    )
    .await;
    let failed = wait_for_picture(&state, "failed").await;
    assert_eq!(saved_picture(&state).await["status"], "failed");
    images.artist.replies.lock().unwrap().push_back(json!({
        "setting":"medieval fantasy","prompt":"A letter with a red wax seal."
    }));
    let (code, _) = post(
        &state,
        "/visuals/regenerate",
        json!({
            "kind":"illustration", "key":failed["id"]
        }),
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    let retried = saved_picture(&state).await;
    assert_eq!(retried["status"], "ready");
    assert_eq!(retried["id"], failed["id"]);
    assert_eq!(retried["handout_kind"], "document");
    assert_eq!(
        *images.last_requested_size.lock().unwrap(),
        Some((1024, 1536))
    );
    assert!(images.prompts.lock().unwrap()[0].contains("red wax seal"));
}
