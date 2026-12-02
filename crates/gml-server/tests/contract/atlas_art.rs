use super::*;

#[tokio::test]
async fn creating_a_world_saves_its_atlas_before_the_automatic_image_finishes() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    images.artist.replies.lock().unwrap().push_back(json!({"setting":"islands","prompt":"Illustrate this paper menagerie atlas with top down coastlines."}));
    let settings = json!({"width":104,"height":72,"site_density":1,"km_per_hex":200});
    let (status,response)=timeout(Duration::from_secs(8),post(&state,"/worlds",json!({
        "draft":true,"title":"Folded sea","world_lore":{"name":"Folded sea","public_premise":"Armadas on a paper sea."},
        "connector_id":"artist","model_id":"artist","atlas_generation":{"seed":73,"settings":settings}
    }))).await.expect("saving the world should not wait for an illustration");
    assert_eq!(status, StatusCode::OK);
    let result: Value = serde_json::from_slice(&response).unwrap();
    let id = result["world"]["id"].as_str().unwrap();
    let path = format!("/worlds/{id}/atlas?summary=true");
    timeout(Duration::from_secs(8), images.started.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let pending = image_log(&state, &path).await;
    assert!(pending.get("atlas").is_none());
    assert_eq!(pending["seed"], 73);
    assert_eq!(pending["settings"]["km_per_hex"], 200);
    assert_eq!(pending["settings"]["width"], 104);
    assert_eq!(pending["art_status"]["status"], "generating");
    assert_eq!(
        state.world_store.launch_content(id).unwrap().2.tiles.len(),
        104 * 72
    );
    images.release.add_permits(1);
    let ready = timeout(Duration::from_secs(8), async {
        loop {
            let view = image_log(&state, &path).await;
            if view["art_status"]["status"] == "ready" {
                break view;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        get(&state, ready["art_url"].as_str().unwrap()).await.1,
        STUB_PNG
    );
}

#[tokio::test]
async fn architect_first_turn_illustrates_the_authored_world_with_its_actual_biomes() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    images.artist.replies.lock().unwrap().push_back(json!({
        "setting":"glass fantasy", "prompt":"Purple seas meet glass fields at the supplied coastlines."
    }));
    let palette = json!([
        {"id":"seas","name":"Purple seas","color":"#781070","terrain":"ocean","description":"An amethyst ocean"},
        {"id":"glass","name":"Glass fields","color":"#b9edde","terrain":"plains","description":"A plain of glass"}
    ]);
    let (status, stream) = post(
        &state,
        "/world-architect/chat",
        json!({
            "message":"Build this world","connector_id":"artist","model_id":"artist",
            "atlas_generation":{"seed":95,"biomes":palette,"illustrate":true}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let result = architect_result(&stream);
    let id = result["world_id"].as_str().unwrap();
    let title = result["world"]["title"].as_str().unwrap();
    assert!(!title.is_empty());
    let image = timeout(Duration::from_secs(8), async {
        loop {
            let map = image_log(&state, &format!("/worlds/{id}/atlas?summary=true")).await;
            if let Some(url) = map["art_url"].as_str().filter(|s| !s.is_empty()) {
                break url.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("atlas artist should finish");
    assert_eq!(get(&state, &image).await.1, STUB_PNG);
    let brief = images
        .artist
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        brief.contains("amethyst ocean") && brief.contains("#b9edde") && brief.contains(title),
        "{brief}"
    );
    let refs = images.last_references.lock().unwrap();
    let png = image::load_from_memory(&refs[0].bytes).unwrap().to_rgb8();
    for color in [[0x78, 0x10, 0x70], [0xb9, 0xed, 0xde]] {
        assert!(png.pixels().any(|pixel| pixel.0 == color));
    }
}

#[tokio::test]
async fn atlas_art_sends_a_png_and_style_and_rejects_an_obsolete_result() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_style":"soft pastels"}).as_object());
    let id = create_saved_world(&state, "Tidal Coast").await;
    let atlas_url = format!("/worlds/{id}/atlas");
    let original = image_log(&state, &atlas_url).await;
    let request = json!({
        "seed":original["seed"], "settings":original["settings"],
        "connector_id":"artist", "model_id":"artist"
    });
    let map_direction = json!({"setting":"maritime fantasy","prompt":"Keep the coastlines of the reference map in place."});
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .push_back(map_direction.clone());
    let art_url = format!("{atlas_url}/art");
    let (status, body) = post(&state, &art_url, request.clone()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let rendered: Value = serde_json::from_slice(&body).unwrap();
    let url = rendered["art_url"].as_str().unwrap();
    assert!(url.starts_with(&format!("/world-assets/{id}/")));
    assert_eq!(get(&state, url).await.1, STUB_PNG);
    assert_eq!(image_log(&state, &atlas_url).await["art_url"], url);
    {
        let sent = images.prompts.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].contains("soft pastels"));
        assert!(sent[0].contains("coastlines"));
        let references = images.last_references.lock().unwrap();
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].media_type, "image/png");
        let terrain = image::load_from_memory(&references[0].bytes)
            .unwrap()
            .to_rgb8();
        assert_eq!(
            *images.last_requested_size.lock().unwrap(),
            Some(terrain.dimensions())
        );
        assert_eq!(terrain.width(), 2048);
        assert!(terrain.width() > terrain.height());
        assert!(terrain
            .pixels()
            .any(|pixel| pixel != terrain.get_pixel(0, 0)));
    }

    state
        .settings
        .update(json!({"image_style":"paper menagerie"}).as_object());
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .push_back(map_direction);
    let worker_state = state.clone();
    let in_flight = tokio::spawn(async move { post(&worker_state, &art_url, request).await });
    timeout(Duration::from_secs(8), images.started.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let seed = original["seed"].as_u64().unwrap() ^ 1;
    let (status, body) = post(
        &state,
        &format!("{atlas_url}/regenerate"),
        json!({
            "seed":seed, "settings":original["settings"]
        }),
    )
    .await;
    images.release.add_permits(1);
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let (status, body) = timeout(Duration::from_secs(8), in_flight)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let regenerated = image_log(&state, &atlas_url).await;
    assert_eq!(regenerated["seed"], seed);
    assert_eq!(regenerated["art_url"], "");
}

const CHART_COLOR: [u8; 4] = [41, 96, 142, 255];

async fn assert_chart_pixels_match_visible_hexes(state: &AppState, view: &Value, map_url: &str) {
    let url = view["art_url"].as_str().unwrap();
    assert!(
        url.starts_with(&format!("{map_url}/illustration?")),
        "{url}"
    );
    let (status, bytes) = get(state, url).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(
        image::guess_format(&bytes).unwrap(),
        image::ImageFormat::Png
    );
    let chart = image::load_from_memory(&bytes).unwrap().to_rgba8();
    let atlas = &view["atlas"];
    let width = atlas["width"].as_u64().unwrap();
    let height = atlas["height"].as_u64().unwrap();
    let tiles: std::collections::BTreeSet<_> = atlas["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tile| (tile["x"].as_u64().unwrap(), tile["y"].as_u64().unwrap()))
        .collect();
    assert!(!tiles.is_empty());
    for y in 0..height {
        for x in 0..width {
            let px = (x as f64 + 0.5 + (y % 2) as f64 * 0.5) / (width as f64 + 0.5);
            let py = (y as f64 * 1.5 + 1.0) / ((height - 1) as f64 * 1.5 + 2.0);
            let rgba = chart
                .get_pixel(
                    (px * f64::from(chart.width())) as u32,
                    (py * f64::from(chart.height())) as u32,
                )
                .0;
            let expected = if tiles.contains(&(x, y)) {
                CHART_COLOR
            } else {
                [0; 4]
            };
            assert_eq!(rgba, expected, "chart cell ({x}, {y}) at {url}");
        }
    }
}

#[tokio::test]
async fn studio_and_campaign_serve_only_discovered_art_pixels() {
    use gml_world::atlas::SiteKind;
    use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};

    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create_saved_world(&state, "Charted Coast").await;
    let map = state.world_store.world_atlas(&id).unwrap().map;
    let dungeon = map
        .sites
        .iter()
        .find(|site| site.kind == SiteKind::Dungeon)
        .unwrap();
    let mut image = Vec::new();
    PngEncoder::new(&mut image)
        .write_image(
            &CHART_COLOR.repeat(128 * 128),
            128,
            128,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    state
        .world_store
        .save_atlas_art(&id, &map, "png", &image)
        .unwrap()
        .unwrap();

    let studio = format!("/worlds/{id}/atlas");
    let preview = image_log(
        &state,
        &format!(
            "{studio}?fog=true&dungeon_fog=true&preview_x={}&preview_y={}",
            dungeon.x, dungeon.y
        ),
    )
    .await;
    assert!(preview["atlas"]["tiles"].as_array().unwrap().len() < map.tiles.len());
    assert!(!preview.to_string().contains(&dungeon.place_id));
    assert_chart_pixels_match_visible_hexes(&state, &preview, &studio).await;

    let character = create_test_character(&state).await;
    let (status, bytes) = post(
        &state,
        "/chats",
        json!({"world_id":id,"story_id":"procedural","character_id":character,"activate":true}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let chat: Value = serde_json::from_slice(&bytes).unwrap();
    let campaign = format!("/chats/{}/atlas", chat["active_chat_id"].as_str().unwrap());
    let player = image_log(&state, &campaign).await;
    assert!(player["atlas"]["tiles"].as_array().unwrap().len() < map.tiles.len());
    assert!(!player.to_string().contains(&dungeon.place_id));
    assert_chart_pixels_match_visible_hexes(&state, &player, &campaign).await;

    let charted = image_log(&state, &format!("{campaign}?fog=false&dungeon_fog=true")).await;
    assert_eq!(
        charted["atlas"]["tiles"].as_array().unwrap().len(),
        map.tiles.len()
    );
    assert!(!charted.to_string().contains(&dungeon.place_id));
    assert_chart_pixels_match_visible_hexes(&state, &charted, &campaign).await;
}
