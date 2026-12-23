use super::*;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use std::io::Cursor;

fn chart(format: ImageFormat, width: u32, height: u32) -> Vec<u8> {
    let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(width, height, Rgb([211, 76, 29])));
    let mut buffer = Cursor::new(Vec::new());
    image.write_to(&mut buffer, format).unwrap();
    buffer.into_inner()
}

async fn upload(state: &AppState, id: &str, revision: &str, bytes: Vec<u8>) -> (StatusCode, Value) {
    let response = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/worlds/{id}/atlas/art?base_revision={revision}"))
                .body(Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn uploaded_originals_round_trip_and_fog_masks_large_oriented_maps_without_an_image_provider()
{
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    state
        .settings
        .update(json!({"image_enabled":false}).as_object());
    let id = create_saved_world(&state, "The hand-painted sea").await;
    let atlas = state.world_store.world_atlas(&id).unwrap();
    let revision = atlas.revision();
    let mut last_file = String::new();
    let mut last_bytes = Vec::new();
    for (format, extension) in [
        (ImageFormat::Png, ".png"),
        (ImageFormat::WebP, ".webp"),
        (ImageFormat::Jpeg, ".jpg"),
    ] {
        let mut bytes = chart(format, 5000, 52);
        if format == ImageFormat::Jpeg {
            let exif =
                b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
            let mut segment = vec![0xff, 0xe1];
            segment.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
            segment.extend_from_slice(exif);
            bytes.splice(2..2, segment);
        }
        let (status, view) = upload(&state, &id, &revision, bytes.clone()).await;
        assert_eq!(status, StatusCode::OK, "{view}");
        assert_eq!(view["revision"], revision);
        assert_eq!(view["art_status"]["status"], "ready");
        let url = view["art_url"].as_str().unwrap();
        assert!(url.ends_with(extension));
        assert_eq!(get(&state, url).await.1, bytes);
        let preview = image_log(&state, &format!("/worlds/{id}/atlas?fog=true")).await;
        let (status, masked) = get(&state, preview["art_url"].as_str().unwrap()).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&masked)
        );
        let masked = image::load_from_memory(&masked).unwrap().to_rgba8();
        assert_eq!(
            masked.dimensions(),
            if format == ImageFormat::Jpeg {
                (52, 5000)
            } else {
                (5000, 52)
            }
        );
        assert!(masked.pixels().any(|pixel| pixel.0 == [0; 4]));
        assert!(masked.pixels().any(|pixel| pixel[3] == 255));
        last_file = url.to_owned();
        last_bytes = bytes;
    }
    let (_, _, campaign) = state.world_store.launch_content(&id).unwrap();
    let name = state
        .world_store
        .campaign_atlas_art(&id, &campaign)
        .unwrap()
        .unwrap();
    assert!(last_file.ends_with(&name));
    let (status, archive) = get(&state, &format!("/worlds/{id}/export")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = post_bytes(
        &state,
        "/library/import?overwrite=1",
        "application/zip",
        archive,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(get(&state, &last_file).await.1, last_bytes);
    assert_eq!(state.world_store.world_atlas(&id).unwrap().map, atlas.map);
}

#[tokio::test]
async fn invalid_oversized_or_stale_uploads_keep_the_installed_map() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create_saved_world(&state, "Atlas").await;
    let revision = state.world_store.world_atlas(&id).unwrap().revision();
    let bytes = chart(ImageFormat::Png, 9, 8);
    let installed = upload(&state, &id, &revision, bytes.clone()).await.1;
    for (file, status, code) in [
        (
            b"GIF89a".to_vec(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_atlas_image",
        ),
        (
            bytes[..20].to_vec(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_atlas_image",
        ),
        (
            chart(ImageFormat::Png, 8193, 1),
            StatusCode::UNPROCESSABLE_ENTITY,
            "atlas_image_dimensions",
        ),
        (
            vec![0; 32 * 1024 * 1024 + 1],
            StatusCode::PAYLOAD_TOO_LARGE,
            "atlas_file_too_large",
        ),
    ] {
        let (actual, error) = upload(&state, &id, &revision, file).await;
        assert_eq!(actual, status, "{error}");
        assert_eq!(error["code"], code);
    }
    let (stale, error) = upload(&state, &id, "outdated", bytes.clone()).await;
    assert_eq!(stale, StatusCode::CONFLICT);
    assert_eq!(error["code"], "atlas_revision_conflict");
    let current = image_log(&state, &format!("/worlds/{id}/atlas?summary=true")).await;
    assert_eq!(current["art_url"], installed["art_url"]);
    assert_eq!(
        get(&state, current["art_url"].as_str().unwrap()).await.1,
        bytes
    );
}

#[tokio::test]
async fn upload_supersedes_a_running_artist_and_a_queued_redraw_of_the_same_map() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_style":"paper menagerie"}).as_object());
    let (status, body) = post(
        &state,
        "/worlds",
        json!({
            "draft":true, "title":"Folded sea", "world_lore":{"name":"Folded sea"},
            "connector_id":"artist", "model_id":"artist", "atlas_generation":{"seed":73}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let world: Value = serde_json::from_slice(&body).unwrap();
    let id = world["world"]["id"].as_str().unwrap();
    timeout(Duration::from_secs(8), images.started.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let revision = state.world_store.world_atlas(id).unwrap().revision();
    let (status, redraw) = post(
        &state,
        &format!("/worlds/{id}"),
        json!({
            "draft":true, "title":"Folded sea", "base_revision":revision,
            "world_lore":{"name":"Folded sea", "world_map_prompt_en":"A fresh watercolor rendering"},
            "connector_id":"artist", "model_id":"artist", "atlas_generation":{"illustrate":true}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let redraw: Value = serde_json::from_slice(&redraw).unwrap();
    assert_eq!(
        state.world_store.world_atlas(id).unwrap().revision(),
        revision
    );
    assert_eq!(redraw["art_status"]["status"], "queued");
    let lock = state.locks.lock().unwrap()[&format!("atlas-art/{id}")]
        .upgrade()
        .unwrap();
    timeout(Duration::from_secs(8), async {
        while Arc::strong_count(&lock) < 3 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let bytes = chart(ImageFormat::Png, 21, 12);
    let (status, custom) = timeout(
        Duration::from_secs(8),
        upload(&state, id, &revision, bytes.clone()),
    )
    .await
    .expect("upload should finish while inference is blocked");
    assert_eq!(status, StatusCode::OK, "{custom}");
    assert_eq!(custom["art_status"]["status"], "ready");
    images.release.add_permits(1);
    let finished = timeout(Duration::from_secs(8), lock.lock()).await.unwrap();
    drop(finished);
    let current = image_log(&state, &format!("/worlds/{id}/atlas?summary=true")).await;
    assert_eq!(current["art_status"]["status"], "ready");
    assert_eq!(current["art_url"], custom["art_url"]);
    assert_eq!(
        get(&state, current["art_url"].as_str().unwrap()).await.1,
        bytes
    );
    assert_eq!(images.prompts.lock().unwrap().len(), 1);
}
