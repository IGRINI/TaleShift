use super::*;
use tokio::sync::oneshot;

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
