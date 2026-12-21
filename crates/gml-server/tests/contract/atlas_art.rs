use super::*;
use std::io::{Cursor, Read};

fn translations(images: &GatedImages, words: &[(&str, &str)]) {
    images.artist.atlas_translations.lock().unwrap().extend(
        words
            .iter()
            .map(|(from, to)| ((*from).into(), (*to).into())),
    );
}

fn exported_files(bytes: &[u8]) -> (String, Vec<u8>) {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert_eq!(zip.len(), 2);
    let mut prompt = String::new();
    zip.by_name("map-prompt.txt")
        .unwrap()
        .read_to_string(&mut prompt)
        .unwrap();
    let mut reference = Vec::new();
    zip.by_name("map-reference.png")
        .unwrap()
        .read_to_end(&mut reference)
        .unwrap();
    (prompt, reference)
}

#[tokio::test]
async fn creating_a_world_saves_its_atlas_before_the_automatic_image_finishes() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_style":"paper menagerie"}).as_object());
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
    state
        .settings
        .update(json!({"image_debug":true}).as_object());
    translations(
        &images,
        &[
            ("Артель", "Glassmakers' Guild"),
            ("Двор ив", "Willow Court"),
            ("Порог Второго Неба", "Threshold of the Second Sky"),
        ],
    );
    let palette = json!([
        {"id":"seas","name":"Purple seas","color":"#781070","terrain":"ocean","description":"An amethyst ocean"},
        {"id":"glass","name":"Glass fields","color":"#b9edde","terrain":"plains","description":"A plain of glass"}
    ]);
    let (status, stream) = post(
        &state,
        "/world-architect/chat",
        json!({
            "message":"Build this world","connector_id":"artist","model_id":"artist",
            "atlas_generation":{"seed":95,"biomes":palette,"illustrate":true,"factions":[
                {"id":"glasswrights", "name":"Артель", "culture":"glassmakers", "architecture":"faceted glass turrets"},
                {"id":"willows", "name":"Двор ив", "culture":"elves", "architecture":"woven willow spires"}
            ]}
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
    assert!(brief.contains(title), "{brief}");
    let (status, downloaded) = get(&state, &format!("/worlds/{id}/atlas/reference.png")).await;
    assert_eq!(status, StatusCode::OK);
    let log = image_log(&state, "/images/debug").await;
    let row = log["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["source"] == "world_atlas")
        .unwrap();
    let url = row["reference_attempts"][0]["urls"][0].as_str().unwrap();
    assert_eq!(get(&state, url).await, (StatusCode::OK, downloaded.clone()));
    let refs = images.last_references.lock().unwrap();
    assert_eq!(refs[0].bytes, downloaded);
    let png = image::load_from_memory(&refs[0].bytes).unwrap().to_rgb8();
    for color in [[0x78, 0x10, 0x70], [0xb9, 0xed, 0xde]] {
        assert!(png.pixels().any(|pixel| pixel.0 == color));
    }
    let sent = images.prompts.lock().unwrap();
    assert!(sent[0].contains("Threshold of the Second Sky") && sent[0].contains("amethyst ocean"));
    assert!(sent[0].contains("trade roads") && sent[0].contains("bridge at its marked crossing"));
    assert!(sent[0].contains("#781070 ocean") && sent[0].contains("#b9edde plains"));
    assert!(sent[0].contains("unlettered"));
    for (name, architecture) in [
        ("Артель", "faceted glass turrets"),
        ("Двор ив", "woven willow spires"),
    ] {
        assert!(brief.contains(name) && sent[0].contains(architecture));
        assert!(!sent[0].contains(name));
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
    state.world_store.update_world(&id, json!({"world_lore":{
        "inhabitants":["Lagoon elves"], "cultures":["Reed-growing guilds"],
        "technologies":["Living willow arches"], "power_centers":["The Salt Council"],
        "hidden_premise":"Sealed treasury underneath the court", "hidden_secrets":["The heir is missing"]
    }})).unwrap();
    let atlas_url = format!("/worlds/{id}/atlas");
    let original = image_log(&state, &atlas_url).await;
    let request = json!({
        "seed":original["seed"], "settings":original["settings"],
        "connector_id":"artist", "model_id":"artist"
    });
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
        for detail in [
            "Lagoon elves",
            "Reed-growing guilds",
            "Living willow arches",
        ] {
            assert_eq!(sent[0].matches(detail).count(), 1, "{detail}");
        }
        assert!(!sent[0].contains("Sealed treasury") && !sent[0].contains("The heir is missing"));
        assert_eq!(sent[0].matches("The Salt Council").count(), 1);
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

#[tokio::test]
async fn export_and_image_provider_share_one_translated_key_for_the_actual_continents() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let seed = 173;
    let mut biomes = json!(gml_world::atlas::default_biomes());
    biomes.as_array_mut().unwrap().push(json!({
        "id":"magma","name":"Magma ridges","color":"#772B19","terrain":"mountains"
    }));
    let regions = json!([
        {"id":"cinder","name":"Пепельная земля","center":{"x":50,"y":50},
         "biome_weights":{"magma":60,"desert":40},"faction_id":"horde",
         "visual_style":"Выжженная земля, лавовые реки и замки из обсидиана."},
        {"id":"meadows","name":"Many Rivers","center":{"x":50,"y":12},
         "biome_weights":{"plains":40,"forest":30,"wetlands":20,"hills":10},
         "faction_id":"league","visual_style":"A patchwork of orchards and reed beds."},
        {"id":"greenwood","name":"Green Coast","center":{"x":17,"y":80},
         "biome_weights":{"forest":95,"plains":5},"faction_id":"court",
         "visual_style":"Dense ancient forest with luminous canopies."},
        {"id":"frost","name":"Monts givrés","center":{"x":83,"y":80},
         "biome_weights":{"mountains":60,"desert":40},"faction_id":"clans",
         "visual_style":"Snowbound peaks above rust-colored canyons."}
    ]);
    let (status, body) = post(
        &state,
        "/worlds",
        json!({"title":"Four shores","draft":true,
            "world_lore":{"technologies":["Бронзовые заслонки"],"cultures":["Mountain dwarves"],
              "power_centers":["Багровая орда"], "hidden_premise":"Sealed treasury", "hidden_secrets":["The heir is missing"]},
            "atlas_generation":{
            "seed":seed,"settings":{"continents":4},"biomes":biomes,"regions":regions,"illustrate":false,
            "factions":[
                {"id":"horde","name":"Багровая орда","culture":"Демоны","architecture":"Базальтовые башни"},
                {"id":"league","name":"Market League","culture":"Humans","architecture":"Timber halls"},
                {"id":"court","name":"Willow Court","culture":"Forest elves","architecture":"Woven towers"},
                {"id":"clans","name":"Copper Clans","culture":"Mountain dwarves","architecture":"Stone citadels"}
            ]
        }}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let world: Value = serde_json::from_slice(&body).unwrap();
    let id = world["world"]["id"].as_str().unwrap();
    let map = state.world_store.world_atlas(id).unwrap().map;
    translations(
        &images,
        &[
            ("Пепельная земля", "Ashen Land"),
            ("Багровая орда", "Crimson Horde"),
            (
                "Выжженная земля, лавовые реки и замки из обсидиана.",
                "Scorched soil, lava rivers and obsidian castles.",
            ),
            ("Демоны", "Demons"),
            ("Базальтовые башни", "Basalt towers"),
            ("Бронзовые заслонки", "Bronze shutters"),
            ("Monts givrés", "Frosted Peaks"),
            ("Гравюра на меди", "Copperplate engraving"),
        ],
    );
    let base_revision = map.revision();
    state
        .settings
        .update(json!({"image_enabled":false, "image_style":"Гравюра на меди"}).as_object());
    let export_url = format!("/worlds/{id}/atlas/art/export");
    let mut request = json!({"base_revision":base_revision,"connector_id":"artist","model_id":"artist",
         "art_direction":"Trace the bays in lapis ink."});
    let (status, bytes) = post(&state, &export_url, request.clone()).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let (prompt, reference) = exported_files(&bytes);
    assert_eq!(
        get(&state, &format!("/worlds/{id}/atlas/reference.png")).await,
        (StatusCode::OK, reference.clone())
    );
    let png = image::load_from_memory(&reference).unwrap().to_rgb8();
    assert!(prompt.contains(&format!("{} × {} pixel frame", png.width(), png.height())));
    let ratio = prompt
        .split(" pixel frame and ")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    let (a, b) = ratio.split_once(':').unwrap();
    assert_eq!(
        png.width() * b.parse::<u32>().unwrap(),
        png.height() * a.parse::<u32>().unwrap()
    );
    assert!(images.prompts.lock().unwrap().is_empty());
    assert_eq!(
        state.world_store.world_atlas(id).unwrap().revision(),
        base_revision
    );
    request["base_revision"] = json!("obsolete");
    assert_eq!(
        post(&state, &export_url, request).await.0,
        StatusCode::CONFLICT
    );
    assert!(!prompt.contains("Sealed treasury") && !prompt.contains("The heir is missing"));
    let translation_calls = images.artist.requests.lock().unwrap().len();
    state
        .settings
        .update(json!({"image_enabled":true}).as_object());
    let (status, body) = post(
        &state,
        &format!("/worlds/{id}/atlas/art"),
        json!({"seed":seed,"settings":map.settings,"connector_id":"artist","model_id":"artist",
            "art_direction":"Trace the bays in lapis ink."}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let prompts = images.prompts.lock().unwrap();
    let sent = &prompts[0];
    assert_eq!(sent, &prompt);
    assert_eq!(images.last_references.lock().unwrap()[0].bytes, reference);
    assert_eq!(
        images.artist.requests.lock().unwrap().len(),
        translation_calls
    );
    assert!(!sent.chars().any(|c| c.is_alphabetic() && !c.is_ascii()));
    for detail in [
        "Basalt towers",
        "Bronze shutters",
        "Demons",
        "Crimson Horde",
        "Magma ridges",
        "Copperplate engraving",
        "Trace the bays in lapis ink.",
        "Terrain swatches",
        "Mountain dwarves",
    ] {
        assert_eq!(sent.matches(detail).count(), 1, "{detail}: {sent}");
    }
    let lines: Vec<_> = sent
        .lines()
        .filter(|line| line.contains(", spanning x "))
        .collect();
    assert_eq!(lines.len(), 4);
    for (region, expected) in map.regions.iter().zip([
        [
            "Ashen Land",
            "Crimson Horde",
            "Demons",
            "lava rivers and obsidian castles",
        ],
        [
            "Many Rivers",
            "Market League",
            "Humans",
            "orchards and reed beds",
        ],
        [
            "Green Coast",
            "Willow Court",
            "Forest elves",
            "luminous canopies",
        ],
        [
            "Frosted Peaks",
            "Copper Clans",
            "Mountain dwarves",
            "rust-colored canyons",
        ],
    ]) {
        let hex = map.region_label_hex(region).unwrap();
        let x = 100.0 * (f64::from(hex.x) + 0.5 + 0.5 * f64::from(hex.y % 2))
            / (f64::from(map.settings.width) + 0.5);
        let y = 100.0 * (1.5 * f64::from(hex.y) + 1.0)
            / (1.5 * f64::from(map.settings.height - 1) + 2.0);
        let rounded = |p: f64| ((p * 10.0).round() / 10.0).round() as u8;
        let [name, ruler, people, style] = expected;
        let anchor = format!(
            "- {name} ({}) at ({}%, {}%), spanning ",
            region.id,
            rounded(x),
            rounded(y)
        );
        let line = lines.iter().find(|line| line.starts_with(&anchor)).unwrap();
        assert!(line.contains(style), "{line}");
        let faction = region.faction_id.as_ref().unwrap();
        assert!(line.contains(&format!("Ruling faction {faction}.")));
        assert!(sent
            .lines()
            .any(|row| row.starts_with(&format!("- {ruler} ({faction})")) && row.contains(people)));
        let mut counts = std::collections::BTreeMap::new();
        let mut total = 0;
        let (mut left, mut right, mut top, mut bottom) = (u16::MAX, 0, u16::MAX, 0);
        for tile in &map.tiles {
            if tile.region_id.as_ref() == Some(&region.id) {
                *counts.entry(tile.biome_id()).or_insert(0) += 1;
                total += 1;
                let col = tile.x * 2 + tile.y % 2;
                left = left.min(col);
                right = right.max(col + 2);
                top = top.min(tile.y * 3);
                bottom = bottom.max(tile.y * 3 + 4);
            }
        }
        let col_pct =
            |c: u16| (100.0 * f64::from(c) / f64::from(map.settings.width * 2 + 1)).round() as u8;
        let row_pct = |r: u16| {
            (100.0 * f64::from(r) / f64::from((map.settings.height - 1) * 3 + 4)).round() as u8
        };
        assert!(line.contains(&format!(
            "x {}–{}% and y {}–{}%",
            col_pct(left),
            col_pct(right),
            row_pct(top),
            row_pct(bottom)
        )));
        for (id, count) in counts {
            let share = (100 * count + total / 2) / total;
            assert!(line.contains(&format!("{id} {share}%")));
        }
    }
    let requests = images.artist.requests.lock().unwrap();
    assert!(requests
        .iter()
        .any(|request| request.to_string().contains("реки")));
    assert_eq!(images.last_references.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn offline_prompt_writer_retries_atlas_creation_export_and_redraw_with_the_map_model() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state_with_provider(&tmp, "artist", "codex");
    let offline = json!({"connector_id":"artist","model_id":"offline"});
    state.settings.update(
        json!({"image_provider":"codex","image_prompt_binding":offline,
        "image_style":"Fine ink"})
        .as_object(),
    );
    translations(&images, &[("Ледяное море", "The Frozen Sea")]);
    let (status, body) = post(
        &state,
        "/worlds",
        json!({
            "title":"Ледяное море","draft":true,"connector_id":"artist","model_id":"artist",
            "atlas_generation":{"seed":73,"illustrate":true,"factions":[]}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let response: Value = serde_json::from_slice(&body).unwrap();
    let id = response["world"]["id"].as_str().unwrap();
    let path = format!("/worlds/{id}/atlas");
    let ready = timeout(Duration::from_secs(8), async {
        loop {
            let summary = image_log(&state, &format!("{path}?summary=true")).await;
            let status = &summary["art_status"]["status"];
            assert_ne!(status, "failed", "{}", summary["art_status"]);
            if status == "ready" {
                break summary;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let mut request =
        json!({"base_revision":ready["revision"],"connector_id":"artist","model_id":"artist"});
    let (status, bytes) = post(&state, &format!("{path}/art/export"), request.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let (prompt, reference) = exported_files(&bytes);
    assert!(prompt.contains("The Frozen Sea"));
    assert!(!prompt.contains("Ледяное море"));
    request["seed"] = ready["seed"].clone();
    request["settings"] = ready["settings"].clone();
    let (status, body) = post(&state, &format!("{path}/art"), request).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(*images.prompts.lock().unwrap(), [prompt.clone(), prompt]);
    assert_eq!(images.last_references.lock().unwrap()[0].bytes, reference);
    assert_eq!(
        images.artist.prompt_calls.lock().unwrap().as_slice(),
        &[("artist".to_owned(), "image_prompt".to_owned(), Some(true))]
    );
    assert_eq!(state.settings.get()["image_prompt_binding"], offline);
}

#[tokio::test]
async fn atlas_uses_the_configured_writer_first_and_does_not_retry_the_same_failed_model() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let id = create_saved_world(&state, "Tidal Coast").await;
    let path = format!("/worlds/{id}/atlas/art/export");
    let revision = state.world_store.world_atlas(&id).unwrap().revision();
    let mut request = json!({"base_revision":revision, "art_direction":"Речные арки",
        "connector_id":"artist","model_id":"offline"});
    let set_writer = |model| {
        state.settings.update(
            json!({
                "image_prompt_binding":{"connector_id":"artist","model_id":model}
            })
            .as_object(),
        )
    };
    set_writer("offline");
    let (status, body) = post(&state, &path, request.clone()).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["code"],
        "atlas_translation_unavailable"
    );
    assert_eq!(images.artist.requests.lock().unwrap().len(), 1);
    set_writer("prompt-editor");
    translations(&images, &[("Речные арки", "River arches")]);
    let (status, bytes) = post(&state, &path, request.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(exported_files(&bytes).0.contains("River arches"));
    assert_eq!(
        images.artist.prompt_calls.lock().unwrap()[0].0,
        "prompt-editor"
    );
    state.settings.update(
        json!({"image_prompt_binding":{"connector_id":"missing","model_id":"offline"}}).as_object(),
    );
    request["model_id"] = json!("artist");
    assert_eq!(post(&state, &path, request).await.0, StatusCode::OK);
    assert_eq!(images.artist.prompt_calls.lock().unwrap()[1].0, "artist");
    assert!(images.prompts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn english_atlas_export_downloads_without_calling_a_model_and_reports_translation_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_enabled":false,"image_style":"Fine ink"}).as_object());
    let world = state.world_store.create_world(json!({
        "title":"Black Pines","world_lore":{"world_map_prompt_en":"Pine woods with glass towers."},
        "atlas_generation":{"seed":95,"illustrate":false,"factions":[]}
    })).unwrap();
    let id = world["id"].as_str().unwrap();
    let base_revision = state.world_store.world_atlas(id).unwrap().revision();
    let path = format!("/worlds/{id}/atlas/art/export");
    let request =
        json!({"base_revision":base_revision,"connector_id":"artist","model_id":"artist"});
    let response = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&path)
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&request).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "application/zip");
    assert_eq!(
        response.headers()["content-disposition"],
        format!("attachment; filename=\"atlas-{id}.zip\"")
    );
    let (prompt, _) = exported_files(&response.into_body().collect().await.unwrap().to_bytes());
    assert_eq!(prompt.matches("Pine woods with glass towers.").count(), 1);
    assert!(images.artist.requests.lock().unwrap().is_empty());
    assert!(images.prompts.lock().unwrap().is_empty());
    translations(&images, &[("Речные арки", "Непереведено")]);
    let mut localized = request;
    localized["art_direction"] = json!("Речные арки");
    let (status, body) = post(&state, &path, localized).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    let error: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(error["code"], "atlas_translation_failed");
    assert!(images.prompts.lock().unwrap().is_empty());

    state
        .settings
        .update(json!({"image_enabled":true}).as_object());
    let (status, body) = post(&state, "/worlds", json!({
        "title":"Marble coast", "draft":true, "world_lore":{"world_map_prompt_en":"Речные арки"},
        "atlas_generation":{"seed":95,"illustrate":true,"factions":[]}, "connector_id":"artist","model_id":"artist"
    })).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let new_world: Value = serde_json::from_slice(&body).unwrap();
    let id = new_world["world"]["id"].as_str().unwrap();
    let path = format!("/worlds/{id}/atlas?summary=true");
    let failed = timeout(Duration::from_secs(8), async {
        loop {
            let summary = image_log(&state, &path).await;
            if summary["art_status"]["status"] == "failed" {
                break summary["art_status"].clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(failed["code"], "atlas_translation_failed");
    assert!(images.prompts.lock().unwrap().is_empty());
}

const CHART_COLOR: [u8; 4] = [41, 96, 142, 255];

async fn assert_chart_pixels_match_visible_hexes(
    state: &AppState,
    view: &Value,
    map_url: &str,
    known_sites_only: bool,
) {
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
    let exposed: std::collections::BTreeSet<_> = atlas
        [if known_sites_only { "sites" } else { "tiles" }]
    .as_array()
    .unwrap()
    .iter()
    .map(|tile| (tile["x"].as_u64().unwrap(), tile["y"].as_u64().unwrap()))
    .collect();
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
            let expected = if exposed.contains(&(x, y)) {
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
    assert_chart_pixels_match_visible_hexes(&state, &preview, &studio, true).await;

    let city = map.sites.iter().find(|s| s.kind == SiteKind::City).unwrap();
    let location = format!(
        "{studio}?fog=true&dungeon_fog=true&preview_x={}&preview_y={}",
        city.x, city.y
    );
    for (query, known) in [
        (location.clone(), false),
        (format!("{location}&preview_site={}", city.place_id), true),
    ] {
        let view = image_log(&state, &query).await;
        assert_eq!(
            view["atlas"]["sites"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["place_id"] == city.place_id),
            known
        );
        assert_chart_pixels_match_visible_hexes(&state, &view, &studio, true).await;
    }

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
    assert_chart_pixels_match_visible_hexes(&state, &player, &campaign, true).await;

    let charted = image_log(&state, &format!("{campaign}?fog=false&dungeon_fog=true")).await;
    assert_eq!(
        charted["atlas"]["tiles"].as_array().unwrap().len(),
        map.tiles.len()
    );
    assert!(!charted.to_string().contains(&dungeon.place_id));
    assert_chart_pixels_match_visible_hexes(&state, &charted, &campaign, false).await;

    let village = map
        .sites
        .iter()
        .find(|s| s.kind == SiteKind::Village)
        .unwrap();
    let query = format!("{location}&preview_site={}", village.place_id);
    let before = image_log(&state, &query).await;
    let (status, before_png) = get(&state, before["art_url"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    let vacant = map.start_hex();
    let mut moved = city.clone();
    moved.x = vacant.x;
    moved.y = vacant.y;
    let edited = state
        .world_store
        .edit_atlas(
            &id,
            &map.revision(),
            gml_world::atlas::AtlasEdits {
                sites: vec![moved],
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
    state
        .world_store
        .save_atlas_art(&id, &edited.map, "png", &image)
        .unwrap()
        .unwrap();
    let after = image_log(&state, &query).await;
    assert_eq!(before["atlas"]["tiles"], after["atlas"]["tiles"]);
    assert_eq!(before["atlas"]["sites"], after["atlas"]["sites"]);
    let (status, after_png) = get(&state, after["art_url"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        before_png, after_png,
        "fog shading must not disclose a hidden city's position"
    );

    let known_village_and_unmarked_dungeons = state
        .world_store
        .edit_atlas(
            &id,
            &edited.revision(),
            gml_world::atlas::AtlasEdits {
                removed_sites: edited
                    .map
                    .sites
                    .iter()
                    .filter(|s| s.place_id != village.place_id && s.kind != SiteKind::Dungeon)
                    .map(|s| s.place_id.clone())
                    .collect(),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
    state
        .world_store
        .save_atlas_art(&id, &known_village_and_unmarked_dungeons.map, "png", &image)
        .unwrap()
        .unwrap();
    let all_public_sites_known = image_log(&state, &query).await;
    assert_eq!(
        all_public_sites_known["atlas"]["sites"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(!all_public_sites_known
        .to_string()
        .contains(&dungeon.place_id));
    assert!(
        all_public_sites_known["atlas"]["tiles"]
            .as_array()
            .unwrap()
            .len()
            > 1
    );
    assert_chart_pixels_match_visible_hexes(&state, &all_public_sites_known, &studio, false).await;
}
