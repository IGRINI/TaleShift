use super::{architect_result, get, install_identity_spy, mock_state, post};
use axum::http::StatusCode;
use gml_types::ParsedCall;
use serde_json::{json, Value};

fn tool_reply<'a>(messages: &'a Value, call_id: &str) -> &'a str {
    messages
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["tool_call_id"] == call_id)
        .unwrap()["content"]
        .as_str()
        .unwrap()
}

#[tokio::test]
async fn story_and_character_architects_share_saved_sites_in_both_rulesets() {
    for mode in ["narrative_v1", "dnd_legacy"] {
        let tmp = tempfile::tempdir().unwrap();
        let mut state = mock_state(&tmp);
        state
            .settings
            .update(json!({"image_enabled":false}).as_object());
        let world_id = super::create_world_for_ruleset(&state, "The Marches", mode).await;
        let map = state.world_store.world_atlas(&world_id).unwrap().map;
        let town = map.sites.iter().find(|s| s.kind.is_settlement()).unwrap();
        let change = json!({"kind":"dungeon","name":"Keeper's Vault","near_place_id":town.place_id,
            "floors":4,"description":"A toll hall stands above the vault.","add_note":"The old keeper forged the crown.",
            "reason":"The story follows four trials beneath the keeper's toll hall."});
        let (_, vault) = map
            .site_edits(true, serde_json::from_value(change.clone()).unwrap())
            .unwrap();
        let spy = install_identity_spy(&mut state);
        let call = |tool, id: &str, args: Value| {
            spy.lock()
                .unwrap()
                .scripted_calls
                .push_back(ParsedCall::new(tool, args.as_object().unwrap().clone(), id));
        };
        let edit_story = if mode == "narrative_v1" {
            "edit_narrative_draft"
        } else {
            "draft_story_plot"
        };
        call(
            "world_map",
            "search",
            json!({"action":"search","kind":town.kind, "center":town.hex(),
            "faction_id":town.faction_id.clone().unwrap_or_default(),"min_buildings":town.buildings.len()}),
        );
        call("world_map", "overview", json!({"action":"inspect"}));
        for (i, tile) in map.tiles.iter().take(16).enumerate() {
            call(
                "world_map",
                &format!("hex-{i}"),
                json!({"action":"inspect","center":tile.hex()}),
            );
        }
        call(
            "world_map",
            "anchor",
            json!({"action":"inspect","place_id":town.place_id}),
        );
        call(
            "world_map",
            "create",
            json!({"action":"create_site","change":change}),
        );
        call(
            "world_map",
            "update",
            json!({"action":"update_site","change":{"place_id":vault,
                "description":"A toll hall stands above the vault and opens at dawn.",
                "reason":"The story starts as the keeper opens the toll hall."}}),
        );
        call(
            edit_story,
            "invalid-place",
            json!({"title":"Unverified opening","atlas_start_site_id":"atlas_missing_vault"}),
        );
        call(
            edit_story,
            "plot",
            json!({"title":"Four trials","atlas_start_site_id":vault,
            "story_brief":"Trials at the vault.","public_intro":"The toll hall opens at dawn.",
            "scene":{"location_id":"toll_hall","title":"The toll hall","description":"The keeper lights the entry hall."}}),
        );
        let (_, story_stream) = post(
            &state,
            "/story-architect/chat",
            json!({"world_id":world_id,"message":"Begin in the vault by the toll hall."}),
        )
        .await;
        let story = architect_result(&story_stream);
        assert_eq!(story["story"]["title"], "Four trials", "{mode}: {story}");
        assert_eq!(story["reply"], "Ответ архитектора");
        let visible_calls = story["calls"].as_array().unwrap();
        let rejected = visible_calls
            .iter()
            .find(|call| call["id"] == "invalid-place")
            .unwrap();
        assert_eq!(rejected["arguments"], json!({}));
        assert_eq!(
            story["story"]["world_ref"]["version"],
            state.world_store.world_version(&world_id).unwrap()
        );
        assert_eq!(
            story["story"]["seed"]["atlas_start_site_id"], vault,
            "{mode}: {story}"
        );
        let saved = state.world_store.world_atlas(&world_id).unwrap().map;
        assert_eq!(saved.site(&vault).unwrap().floors, Some(4));
        assert!(saved
            .site(&vault)
            .unwrap()
            .description
            .contains("opens at dawn"));
        {
            let spy = spy.lock().unwrap();
            let last = spy.messages.last().unwrap();
            let found: Value = serde_json::from_str(tool_reply(last, "search")).unwrap();
            assert_eq!(found["sites"][0]["place_id"], town.place_id);
            assert!(tool_reply(last, "invalid-place").contains("Unknown atlas place_id"));
            let created: Value = serde_json::from_str(tool_reply(last, "create")).unwrap();
            assert_eq!(created["place_id"], vault);
            assert_eq!(created["site"]["notes"][0], change["add_note"]);
        }

        call(
            "world_map",
            "inspect",
            json!({"action":"inspect","place_id":vault}),
        );
        call(
            "world_map",
            "layout",
            json!({"action":"generate","seed":32}),
        );
        call(
            "world_map",
            "revise",
            json!({"action":"update_site","change":{"place_id":vault,
            "description":"The keeper's public toll hall also houses a school.","reason":"The hero studied in the established toll hall."}}),
        );
        let edit_hero = if mode == "narrative_v1" {
            "edit_narrative_draft"
        } else {
            "draft_player_character"
        };
        call(
            edit_hero,
            "hero",
            json!({"name":"Sedge","background":"A pupil at Keeper's Vault.","origin_site_id":vault}),
        );
        let (_, char_stream) = post(
            &state,
            "/character-architect/chat",
            json!({"story_id":story["story_id"],"message":"Make a pupil from the toll hall."}),
        )
        .await;
        let hero = architect_result(&char_stream);
        assert_eq!(
            hero["character"]["payload"]["player_character"]["origin_site_id"], vault,
            "{mode}: {hero}"
        );
        assert!(
            !String::from_utf8_lossy(&char_stream).contains(change["add_note"].as_str().unwrap())
        );
        let spy = spy.lock().unwrap();
        let last = spy.messages.last().unwrap();
        let inspected: Value = serde_json::from_str(tool_reply(last, "inspect")).unwrap();
        assert_eq!(
            inspected["site"]["description"],
            saved.site(&vault).unwrap().description
        );
        assert!(inspected["site"].get("notes").is_none());
        assert!(tool_reply(last, "layout").starts_with("World map error:"));
        assert!(!last
            .to_string()
            .contains(change["add_note"].as_str().unwrap()));
        let edited = state.world_store.world_atlas(&world_id).unwrap().map;
        assert_eq!(edited.seed, map.seed);
        assert!(edited.site(&vault).unwrap().description.contains("school"));
        assert_eq!(
            edited.site(&vault).unwrap().notes,
            saved.site(&vault).unwrap().notes
        );
    }
}

#[tokio::test]
async fn studio_form_saves_validate_new_site_ids_and_allow_repairing_old_ones() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let world = super::create_saved_world(&state, "The Marches").await;
    let spy = install_identity_spy(&mut state);
    let sites = state.world_store.world_atlas(&world).unwrap().map.sites;
    let anchor = &sites[0].place_id;
    let missing = "atlas_unknown";
    let story_request = |seed| json!({"title":"Road","world_id":world,"plot":seed});
    let char_request = |origin| {
        json!({"title":"Rider","world_id":world,
        "payload":{"player_character":{"name":"Rider","origin_site_id":origin}}})
    };
    let conflict = json!({"atlas_start_site_id":anchor,"scene":{"location_id":sites[1].place_id}});
    for seed in [json!({"scene":{"location_id":missing}}), conflict.clone()] {
        assert_eq!(
            post(&state, "/stories", story_request(seed)).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        post(&state, "/characters", char_request(missing)).await.0,
        StatusCode::BAD_REQUEST
    );
    let (_, story_bytes) = post(
        &state,
        "/stories",
        story_request(json!({"atlas_start_site_id":anchor})),
    )
    .await;
    let story = serde_json::from_slice::<Value>(&story_bytes).unwrap()["story"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, hero_bytes) = post(&state, "/characters", char_request(anchor)).await;
    let hero = serde_json::from_slice::<Value>(&hero_bytes).unwrap()["character"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, error) = post(
        &state,
        &format!("/stories/{story}"),
        json!({"seed":{"scene":{"location_id":sites[1].place_id}}}),
    )
    .await;
    assert!(String::from_utf8_lossy(&error).contains("different mapped places"));
    let sheet = |id| json!({"name":"Rider","origin_site_id":id});
    assert_eq!(
        post(
            &state,
            &format!("/characters/{hero}/draft"),
            json!({"player_character":sheet(missing)})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for (url, body) in [
        (
            "/story-architect/chat",
            json!({"story_id":story,"message":"Edit","draft":{"atlas_start_site_id":missing}}),
        ),
        (
            "/character-architect/chat",
            json!({"character_id":hero,"message":"Edit","draft":sheet(missing)}),
        ),
    ] {
        let (_, events) = post(&state, url, body).await;
        assert_eq!(architect_result(&events)["kind"], "architect_error");
        assert!(String::from_utf8_lossy(&events).contains("Unknown atlas place_id"));
    }
    assert!(spy.lock().unwrap().messages.is_empty());
    state
        .story_store
        .lock()
        .unwrap()
        .update_story(&story, json!({"seed":{"atlas_start_site_id":missing}}))
        .unwrap();
    state
        .character_store
        .lock()
        .unwrap()
        .snapshot_character(&hero, sheet(missing))
        .unwrap();
    for id in [missing, anchor] {
        assert_eq!(
            post(
                &state,
                &format!("/stories/{story}"),
                json!({"seed":{"atlas_start_site_id":id}})
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            post(
                &state,
                &format!("/characters/{hero}/draft"),
                json!({"player_character":sheet(id)})
            )
            .await
            .0,
            StatusCode::OK
        );
    }
}

#[tokio::test]
async fn architect_builds_a_four_continent_world_and_revises_its_regional_art() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    state
        .settings
        .update(json!({"image_enabled":false}).as_object());
    let spy = install_identity_spy(&mut state);
    let script = |name, id: &str, args: Value| {
        spy.lock()
            .unwrap()
            .scripted_calls
            .push_back(ParsedCall::new(name, args.as_object().unwrap().clone(), id));
    };
    let mut regions = json!([
        {"id":"cinder","name":"Cinder","center":{"x":50,"y":50},"faction_id":"demons",
            "biome_weights":{"ash":2,"magma":1},"visual_style":"Scorched plains, magma peaks and obsidian castles."},
        {"id":"marches","name":"Free Marches","center":{"x":50,"y":16},"faction_id":"humans",
            "biome_weights":{"plains":2,"forest":1,"hills":1,"wetlands":1},"visual_style":"Patchwork woods, fields and rivers."},
        {"id":"canopy","name":"Green Court","center":{"x":18,"y":75},"faction_id":"elves",
            "biome_weights":{"forest":9,"plains":1},"visual_style":"Great trees with interwoven boughs."},
        {"id":"holds","name":"High Holds","center":{"x":82,"y":75},"faction_id":"dwarves",
            "biome_weights":{"desert":1,"mountains":1},"visual_style":"Red canyons beneath snow-capped ridges."}
    ]);
    let factions: Vec<_> = [
        ("demons", "Basalt castles"),
        ("humans", "Timber market halls"),
        ("elves", "Living canopy halls"),
        ("dwarves", "Gates cut into cliffs"),
    ]
    .into_iter()
    .map(|(id, style)| json!({"id":id,"name":id,"culture":id,"architecture":style}))
    .collect();
    let mut palette = json!(gml_world::atlas::default_biomes());
    palette.as_array_mut().unwrap().extend([
        json!({"id":"ash","name":"Ash waste","terrain":"desert","color":"#543a3c","description":"Soot covers bare soil."}),
        json!({"id":"magma","name":"Magma peaks","terrain":"mountains","color":"#ae402b","description":"Glowing volcanic peaks."}),
    ]);
    script(
        "draft_world_bible",
        "lore",
        json!({
            "title":"Four shores","public_premise":"The peoples sail around the demon citadel."
        }),
    );
    script(
        "world_map",
        "layout",
        json!({
            "action":"generate","seed":810,"regions":regions,"factions":factions,
            "settings":{"island_density":0},"biomes":palette
        }),
    );
    script("world_map", "inspect", json!({"action":"inspect"}));
    let (_, stream) = post(
        &state,
        "/world-architect/chat",
        json!({
            "message":"Make a central land of ash surrounded by three peoples' continents.",
            "atlas_generation":{"settings":{"continents":2},"illustrate":false}
        }),
    )
    .await;
    let result = architect_result(&stream);
    let id = result["world_id"].as_str().unwrap();
    assert_eq!(result["world"]["title"], "Four shores");
    let map = state.world_store.world_atlas(id).unwrap().map;
    assert_eq!(map.settings.continents, 4);
    assert_eq!(map.seed, 810);
    {
        let spy = spy.lock().unwrap();
        let schema = spy.tools[0]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["function"]["name"] == "world_map")
            .unwrap();
        let fields =
            &schema["function"]["parameters"]["properties"]["regions"]["items"]["properties"];
        assert_eq!(
            fields["biome_weights"]["additionalProperties"]["type"],
            "integer"
        );
        let inspect: Value =
            serde_json::from_str(tool_reply(spy.messages.last().unwrap(), "inspect")).unwrap();
        assert_eq!(inspect["regions"], json!(map.regions));
        for region in &map.regions {
            let counts = &inspect["region_biome_hexes"][&region.id];
            for biome_id in region.biome_weights.keys() {
                let expected = map
                    .tiles
                    .iter()
                    .filter(|tile| {
                        tile.region_id.as_ref() == Some(&region.id) && tile.biome_id() == biome_id
                    })
                    .count();
                assert!(expected > 0);
                assert_eq!(counts[biome_id], expected);
            }
        }
    }

    regions[0]["visual_style"] = json!("Crimson lava illuminates basalt fortresses.");
    script(
        "world_map",
        "style",
        json!({"action":"configure","regions":regions}),
    );
    let mut moved = regions.clone();
    moved[0]["center"]["x"] = json!(40);
    script(
        "world_map",
        "move",
        json!({"action":"configure","regions":moved}),
    );
    script(
        "world_map",
        "wrong_count",
        json!({
            "action":"generate","regions":regions,"settings":{"continents":3}
        }),
    );
    let (_, stream) = post(
        &state,
        "/world-architect/chat",
        json!({
            "message":"Illuminate the demon castles with crimson lava.","world_id":id
        }),
    )
    .await;
    assert_eq!(architect_result(&stream)["ok"], true);
    let saved = state.world_store.world_atlas(id).unwrap().map;
    assert_eq!(saved.seed, map.seed);
    assert_eq!(saved.tiles, map.tiles);
    assert_eq!(saved.sites, map.sites);
    let cinder = saved
        .regions
        .iter()
        .find(|region| region.id == "cinder")
        .unwrap();
    assert_eq!(
        cinder.visual_style,
        "Crimson lava illuminates basalt fortresses."
    );
    let spy = spy.lock().unwrap();
    let last = spy.messages.last().unwrap();
    assert!(tool_reply(last, "move").contains("Use generate"));
    assert!(tool_reply(last, "wrong_count").starts_with("World map error:"));
}

#[tokio::test]
async fn architect_configure_relabels_biomes_and_rescales_the_map_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    state
        .settings
        .update(json!({"image_enabled":false}).as_object());
    let spy = install_identity_spy(&mut state);
    let id = super::create_saved_world(&state, "High canopy").await;
    let previous = state.world_store.world_atlas(&id).unwrap().map;
    let mut palette = previous.biomes.clone();
    let forest = palette.iter_mut().find(|b| b.id == "forest").unwrap();
    forest.name = "Crystal canopy".into();
    forest.description = "Trees grow translucent leaves".into();
    forest.color = "#7840A0".into();
    spy.lock()
        .unwrap()
        .scripted_calls
        .push_back(ParsedCall::new(
            "world_map",
            json!({"action":"configure","settings":{"km_per_hex":700},"biomes":palette})
                .as_object()
                .unwrap()
                .clone(),
            "configure",
        ));
    let (_, stream) = post(&state, "/world-architect/chat", json!({
        "message":"Scale each hex to seven hundred kilometres and tint the tree canopy.","world_id":id
    })).await;
    assert_eq!(architect_result(&stream)["ok"], true);
    let current = state.world_store.world_atlas(&id).unwrap().map;
    assert_eq!(current.settings.km_per_hex, 700);
    assert_eq!(current.seed, previous.seed);
    assert_eq!(current.sites, previous.sites);
    assert_eq!(current.tiles, previous.tiles);
    assert_eq!(current.biomes, palette);
}

#[tokio::test]
async fn world_architect_operates_the_new_package_map_across_rulesets() {
    for mode in ["dnd_legacy", "narrative_v1"] {
        let tmp = tempfile::tempdir().unwrap();
        let mut state = mock_state(&tmp);
        let spy = install_identity_spy(&mut state);
        state
            .settings
            .update(json!({"image_enabled":false, "response_language":"ru"}).as_object());
        {
            let mut spy = spy.lock().unwrap();
            for (id, args) in [
                (
                    "generate",
                    json!({"action":"generate","seed":81,
                        "settings":{"height":30,"river_density":0,"lake_density":3,"island_density":1,"dungeon_density":12},"illustrate":false}),
                ),
                ("inspect", json!({"action":"inspect"})),
            ] {
                spy.scripted_calls.push_back(ParsedCall::new(
                    "world_map",
                    args.as_object().unwrap().clone(),
                    id,
                ));
            }
        }
        let palette = json!([
            {"id":"seas","name":"Purple seas","color":"#781070","terrain":"ocean","description":"An amethyst ocean"},
            {"id":"ground","name":"Glass fields","color":"#b9edde","terrain":"plains","description":"Opaque glass grass"}
        ]);
        let (status, stream) = post(&state, "/world-architect/chat", json!({
            "ruleset_id":mode, "message":"Make this map thirty rows tall.",
            "draft":{"title":"Glassworld","world_lore":{"name":"Glassworld","public_premise":"Glass under an empty sky."}},
            "atlas_generation":{"settings":{"width":97,"height":24,"km_per_hex":230,"settlement_density":3},"biomes":palette,"illustrate":false}
        })).await;
        assert_eq!(status, StatusCode::OK);
        let result = architect_result(&stream);
        let id = result["world_id"]
            .as_str()
            .expect("world architect completed");
        assert_eq!(
            state.world_store.get_world(id).unwrap()["atlas_content_locale"],
            "ru"
        );
        let (_, body) = get(&state, &format!("/worlds/{id}/atlas")).await;
        let actual: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(actual["seed"], 81, "{mode}: {result}");
        assert_eq!(actual["settings"]["height"], 30);
        assert_eq!(actual["settings"]["width"], 97);
        assert_eq!(actual["settings"]["km_per_hex"], 230);
        assert_eq!(actual["settings"]["settlement_density"], 3);
        assert_eq!(actual["settings"]["dungeon_density"], 12);
        let sites = actual["atlas"]["sites"].as_array().unwrap();
        let count = |kinds: &[&str]| {
            sites
                .iter()
                .filter(|s| kinds.contains(&s["kind"].as_str().unwrap()))
                .count()
        };
        assert_eq!(count(&["city", "village"]), 4);
        assert_eq!(count(&["dungeon", "ruin"]), 16);
        assert_eq!(actual["settings"]["river_density"], 0);
        assert_eq!(actual["settings"]["lake_density"], 3);
        assert_eq!(actual["settings"]["island_density"], 1);
        assert!(actual["atlas"]["geography"]["rivers"]
            .as_array()
            .unwrap()
            .is_empty());
        let spy = spy.lock().unwrap();
        let schema = spy.tools[0]
            .as_array()
            .unwrap()
            .iter()
            .find(|schema| schema["function"]["name"] == "world_map")
            .unwrap();
        assert_eq!(
            schema["function"]["parameters"]["properties"]["action"]["enum"],
            json!([
                "search",
                "inspect",
                "create_site",
                "update_site",
                "configure",
                "generate"
            ])
        );
        let details: Value =
            serde_json::from_str(tool_reply(spy.messages.last().unwrap(), "inspect")).unwrap();
        assert_eq!(details["world_id"], id);
        assert_eq!(details["initial_creation"], true);
        assert_eq!(details["biomes"], palette);
        assert_eq!(details["tiles"], 97 * 30);
        for (total, feature) in [
            ("river_segments", "rivers"),
            ("lake_hexes", "lakes"),
            ("small_island_hexes", "islands"),
        ] {
            assert_eq!(
                details[total],
                actual["atlas"]["geography"][feature]
                    .as_array()
                    .unwrap()
                    .len()
            );
        }
    }
}

#[tokio::test]
async fn world_architect_can_order_illustration_without_replacing_terrain() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let (_, stream) = post(
        &state,
        "/world-architect/chat",
        json!({
            "message":"Create a test map","atlas_generation":{"seed":95,"illustrate":false}
        }),
    )
    .await;
    let created = architect_result(&stream);
    let id = created["world_id"].as_str().unwrap();
    let previous = state.world_store.world_atlas(id).unwrap().map;
    spy.lock()
        .unwrap()
        .scripted_calls
        .push_back(ParsedCall::new(
            "world_map",
            json!({"action":"illustrate"}).as_object().unwrap().clone(),
            "draw",
        ));
    let (_, stream) = post(
        &state,
        "/world-architect/chat",
        json!({"world_id":id,"message":"Draw that map."}),
    )
    .await;
    assert_eq!(architect_result(&stream)["calls"][0]["name"], "world_map");
    let spy = spy.lock().unwrap();
    let schema = spy.tools[0]
        .as_array()
        .unwrap()
        .iter()
        .find(|schema| schema["function"]["name"] == "world_map")
        .unwrap();
    assert!(
        schema["function"]["parameters"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("illustrate"))
    );
    let reported: Value =
        serde_json::from_str(tool_reply(spy.messages.last().unwrap(), "draw")).unwrap();
    assert_eq!(reported["seed"], previous.seed);
    assert_eq!(reported["initial_creation"], false);
    assert!(!reported["illustration"].is_null());
    assert_eq!(state.world_store.world_atlas(id).unwrap().map, previous);
}

#[tokio::test]
async fn architect_moves_an_established_catalog_without_replacing_or_duplicating_places() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    state
        .settings
        .update(json!({"image_enabled":false,"response_language":"ru-RU"}).as_object());
    let id = super::create_saved_world(&state, "Архипелаг").await;
    let saved = state.world_store.world_atlas(&id).unwrap();
    let mut town = saved.map.sites[0].clone();
    town.name = "Северная Гавань".into();
    town.description = "Город на скале".into();
    town.notes = vec!["Тайный ход".into()];
    let before = state
        .world_store
        .edit_atlas(
            &id,
            &saved.revision(),
            gml_world::atlas::AtlasEdits {
                sites: vec![town],
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap()
        .map;
    for seed in [149, 215] {
        spy.lock()
            .unwrap()
            .scripted_calls
            .push_back(ParsedCall::new(
                "world_map",
                json!({"action":"generate","seed":seed,"settings":{"width":64,"height":48}})
                    .as_object()
                    .unwrap()
                    .clone(),
                "generate",
            ));
        let (_, stream) = post(
            &state,
            "/world-architect/chat",
            json!({
                "world_id":id, "message":"Перенеси места на новую карту."
            }),
        )
        .await;
        assert_eq!(architect_result(&stream)["ok"], true);
        let after = state.world_store.world_atlas(&id).unwrap().map;
        assert_eq!(after.seed, seed);
        assert_eq!(after.sites.len(), before.sites.len());
        for site in &before.sites {
            let placed = after.site(&site.place_id).unwrap();
            assert_eq!(
                placed,
                &gml_world::atlas::AtlasSite {
                    x: placed.x,
                    y: placed.y,
                    ..site.clone()
                }
            );
        }
        after.validate().unwrap();
    }
}
