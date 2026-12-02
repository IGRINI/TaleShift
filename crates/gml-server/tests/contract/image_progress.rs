use super::*;
use tokio::sync::oneshot;

#[tokio::test]
async fn debug_references_preserve_provider_bytes_order_attempts_and_clear_with_the_log() {
    use base64::Engine as _;
    use gml_llm::ImageReference;
    use sha2::{Digest, Sha256};

    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let jpeg = b"\xff\xd8\xff\xe0reference";
    let reference = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let url = |bytes: &[u8]| format!("/images/debug/references/{:x}", Sha256::digest(bytes));
    let (first, second) = (url(jpeg), url(STUB_PNG));
    let request = json!({"prompt":"A quiet forest clearing under a pale dawn sky.", "apply_style":false,
        "references":[reference(jpeg), reference(STUB_PNG), reference(jpeg)]});
    assert_eq!(
        post(&state, "/images/generate", request.clone()).await.0,
        StatusCode::OK
    );
    assert_eq!(get(&state, &first).await.0, StatusCode::NOT_FOUND);

    state
        .settings
        .update(json!({"image_debug":true}).as_object());
    assert_eq!(
        post(&state, "/images/generate", request).await.0,
        StatusCode::OK
    );
    let originals = images.last_references.lock().unwrap().clone();
    assert_eq!(originals[0].bytes, jpeg);
    assert_eq!(originals[1].bytes, STUB_PNG);
    let page = image_log(&state, "/images/debug").await;
    let entry = &page["entries"][0];
    let id = entry["id"].as_i64().unwrap();
    assert_eq!(
        entry["reference_attempts"],
        json!([{"attempt":1,"provider":"grok","urls":[first,second,first]}])
    );
    assert_eq!(get(&state, &first).await, (StatusCode::OK, jpeg.to_vec()));
    assert_eq!(
        get(&state, &second).await,
        (StatusCode::OK, STUB_PNG.to_vec())
    );
    assert!(!page.to_string().contains(&reference(jpeg)));

    let resized = b"\x89PNG\r\n\x1a\nprocessed".to_vec();
    let retry = vec![
        originals[1].clone(),
        ImageReference {
            bytes: jpeg.to_vec(),
            media_type: "image/jpeg".into(),
        },
    ];
    assert!(state
        .store
        .record_image_log_inputs(id, 2, "local", &retry)
        .unwrap());
    state
        .store
        .record_prepared_image_inputs(id, 2, &[None, Some(resized.clone())])
        .unwrap();
    drop(state);
    let reopened = mock_state(&tmp);
    let after = image_log(&reopened, "/images/debug").await;
    assert_eq!(
        after["entries"][0]["reference_attempts"][1],
        json!({
            "attempt":2, "provider":"local", "urls":[second,first], "prepared_urls":[second,url(&resized)]
        })
    );
    assert_eq!(
        get(&reopened, &url(&resized)).await,
        (StatusCode::OK, resized.clone())
    );
    assert_eq!(
        post(&reopened, "/images/debug/clear", json!({})).await.0,
        StatusCode::OK
    );
    assert!(!reopened
        .store
        .record_image_log_inputs(id, 3, "local", &retry)
        .unwrap());
    reopened
        .store
        .record_prepared_image_inputs(id, 2, &[Some(resized.clone())])
        .unwrap();
    for path in [first, second, url(&resized)] {
        assert_eq!(get(&reopened, &path).await.0, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn cancelling_the_second_species_keeps_the_first_and_its_running_illustration() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let (_, bytes) = post(
        &state,
        "/bestiaries",
        json!({"name":"Rivers","style_override":"paper menagerie"}),
    )
    .await;
    let book = serde_json::from_slice::<Value>(&bytes).unwrap()["collection"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (resume_second, wait) = oneshot::channel();
    *images.artist.hold_second_species.lock().unwrap() = Some(wait);
    let response = build_router(state.clone()).oneshot(Request::post("/bestiary/generate")
        .header("Accept","text/event-stream")
        .body(Body::from(json!({"brief":"Riverside fauna","count":3,"collection_id":book,"connector_id":"artist","model_id":"artist"}).to_string())).unwrap()).await.unwrap();
    let mut body = response.into_body();
    let mut job = String::new();
    let mut first = String::new();
    timeout(Duration::from_secs(8), async {
        loop {
            let frame = body.frame().await.unwrap().unwrap().into_data().unwrap();
            for event in sse_payloads(std::str::from_utf8(&frame).unwrap()) {
                let data = &event["data"];
                match data["stage"].as_str() {
                    Some("context") => job = data["job"].as_str().unwrap().to_owned(),
                    Some("published") => first = data["id"].as_str().unwrap().to_owned(),
                    Some("draft") if data["first"] == 2 => return,
                    _ => {}
                }
            }
        }
    })
    .await
    .unwrap();
    timeout(Duration::from_secs(8), images.started.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    assert!(images
        .artist
        .prompt_calls
        .lock()
        .unwrap()
        .iter()
        .any(|(_, role, _)| role == "image_prompt"));
    let list = format!("/bestiaries/{book}/creatures");
    let saved = image_log(&state, &list).await;
    assert_eq!(saved["creatures"].as_array().unwrap().len(), 1);
    assert_eq!(saved["creatures"][0]["id"], first);
    let (status, _) = post(
        &state,
        &format!("/bestiary/generate/{job}/cancel"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let tail = timeout(Duration::from_secs(2), body.collect())
        .await
        .unwrap()
        .unwrap()
        .to_bytes();
    let frames = sse_payloads(std::str::from_utf8(&tail).unwrap());
    let result = &frames.iter().find(|e| e["kind"] == "result").unwrap()["data"];
    assert_eq!(result["cancelled"], true);
    assert_eq!(result["creatures"].as_array().unwrap().len(), 1);
    assert!(resume_second.send(()).is_err());
    images.release.add_permits(1);
    timeout(Duration::from_secs(8), async {
        loop {
            let saved = image_log(&state, &list).await;
            assert_eq!(saved["creatures"].as_array().unwrap().len(), 1);
            if saved["creatures"][0]["image"].is_string() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn bestiary_prompt_rejections_stream_with_image_logging_off() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_debug":false}).as_object());
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .extend([json!({}), json!({}), json!({})]);
    let response = build_router(state.clone()).oneshot(Request::post("/images/generate")
        .header("Accept","text/event-stream")
        .body(Body::from(json!({"bestiary_creature_id":"signal_raven","prompt":"A raven with hidden antlers"}).to_string())).unwrap()).await.unwrap();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let events = sse_payloads(std::str::from_utf8(&bytes).unwrap());
    let stages: Vec<_> = events
        .iter()
        .filter(|e| e["data"]["step"] == "prompt_write")
        .map(|e| &e["data"]["attempt"])
        .collect();
    assert_eq!(json!(stages), json!([1, 2, 3]));
    let failure = &events.iter().find(|e| e["kind"] == "error").unwrap()["data"];
    assert_eq!(failure["status"], 422);
    assert_eq!(failure["code"], "image_prompt_rejected");
    assert!(failure["error"].as_str().unwrap().contains("3 attempts"));
    let requests = images.artist.requests.lock().unwrap();
    assert!(requests[0].to_string().contains("Omit hidden antlers"));
    assert!(images.prompts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn long_poll_sees_the_writer_before_the_renderer_and_the_same_row_finishes() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_debug":true}).as_object());
    let (started, writing) = oneshot::channel();
    let (release, wait) = oneshot::channel();
    *images.artist.hold_write.lock().unwrap() = Some((started, wait));
    let revision = image_log(&state, "/images/debug").await["revision"]
        .as_u64()
        .unwrap();
    let app = state.clone();
    let draw = tokio::spawn(async move {
        post(
            &app,
            "/images/generate",
            json!({"prompt":"Нарисуй оленя", "apply_style":false}),
        )
        .await
        .0
    });
    timeout(Duration::from_secs(8), writing)
        .await
        .unwrap()
        .unwrap();
    let running = timeout(
        Duration::from_secs(2),
        image_log(&state, &format!("/images/debug?revision={revision}")),
    )
    .await
    .unwrap();
    let row = &running["entries"][0];
    assert_eq!(row["status"], "running");
    let stages = row["stages"].as_array().unwrap();
    assert_eq!(stages[0]["name"], "context");
    assert_eq!(stages.last().unwrap()["name"], "prompt_write");
    assert!(stages.last().unwrap()["input_chars"].as_u64().unwrap() > 0);
    assert!(images.prompts.lock().unwrap().is_empty());
    release.send(()).unwrap();
    assert_eq!(draw.await.unwrap(), StatusCode::OK);
    let done = image_log(&state, "/images/debug").await;
    assert_eq!(done["entries"].as_array().unwrap().len(), 1);
    let result = &done["entries"][0];
    assert_eq!(result["id"], row["id"]);
    assert_eq!(result["status"], "ok");
    assert_eq!(result["images"], 1);
    let stages = result["stages"].as_array().unwrap();
    assert!(stages.iter().any(|s| s["name"] == "prompt_check"));
    assert!(stages.iter().any(|s| s["name"] == "remote_render"));
    assert!(stages
        .windows(2)
        .all(|p| p[0]["offset_ms"].as_u64() <= p[1]["offset_ms"].as_u64()));
}

#[tokio::test]
async fn failed_preparation_is_visible_even_without_a_provider_request() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_debug":true}).as_object());
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .extend([json!({}), json!({}), json!({})]);
    assert_eq!(
        post(&state, "/images/generate", json!({"prompt":"Олень"}))
            .await
            .0,
        StatusCode::BAD_GATEWAY
    );
    let log = image_log(&state, "/images/debug").await;
    let row = &log["entries"][0];
    assert_eq!(row["status"], "error");
    assert_eq!(row["http_status"], 502);
    assert_eq!(
        row["stages"].as_array().unwrap().last().unwrap()["attempt"],
        3
    );
    assert!(row["error"].as_str().unwrap().contains("3 attempts"));
    assert!(images.prompts.lock().unwrap().is_empty());
}
