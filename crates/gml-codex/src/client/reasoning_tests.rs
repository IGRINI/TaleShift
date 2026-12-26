use super::*;

#[test]
fn compact_override_uses_only_its_own_advertised_levels_and_keeps_lite_context() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::from_env();
    cfg.codex_compact_model = "gpt-5.6-luna".into();
    let cfg = Arc::new(cfg);
    let settings = Arc::new(RuntimeSettings::new(&cfg, dir.path().join("settings.json")));
    settings.update(json!({"compact_reasoning_effort":"minimal"}).as_object());
    let client = CodexClient::new(cfg, settings);
    client.set_model("main");
    let payload = || client.payload(&json!([]), None, Some(true), true, "compact");
    client
        .protocols
        .update(&[json!({"id":"main","supported_reasoning_levels":["minimal"]})]);
    assert_eq!(payload()["reasoning"], json!({"context":"all_turns"}));
    client.protocols.update(&[json!({
        "id":"gpt-5.6-luna","supported_reasoning_levels":["minimal"]
    })]);
    assert_eq!(payload()["reasoning"]["effort"], "minimal");
}

#[test]
fn catalog_gates_requests_by_actual_role_model_without_rewriting_saved_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::from_env();
    cfg.codex_compact_model = "compact".into();
    let cfg = Arc::new(cfg);
    let settings = Arc::new(RuntimeSettings::new(&cfg, dir.path().join("settings.json")));
    assert_eq!(settings.options()["codex_compact_model"], "compact");
    settings.update(
        json!({
            "gm_reasoning_effort":"persistent", "gm_reasoning_summary":"auto",
            "npc_reasoning_effort":"medium", "compact_reasoning_effort":"high",
            "image_prompt_reasoning_effort":"ultra"
        })
        .as_object(),
    );
    let client = CodexClient::new(cfg, settings.clone());
    let catalog = &client.protocols;
    catalog.update(&[
        json!({"id":"astra","supported_reasoning_levels":[{"effort":"persistent"},"medium","ultra"]}),
        json!({"id":"luna","supported_reasoning_efforts":["medium"],"supports_reasoning_summaries":false}),
        json!({"id":"compact","reasoning_efforts":["high"]}),
        json!({"id":"no-levels","supported_reasoning_levels":[],"use_responses_lite":true}),
    ]);
    let payload = |role| client.payload(&json!([]), None, Some(true), false, role);
    client.set_model("astra");
    assert_eq!(payload("gm")["reasoning"]["effort"], "persistent");
    assert_eq!(payload("image_prompt")["reasoning"]["effort"], "ultra");
    assert_eq!(payload("compact")["reasoning"]["effort"], "high");
    client.set_model("luna");
    assert!(payload("gm").get("reasoning").is_none());
    assert!(payload("image_prompt").get("reasoning").is_none());
    assert_eq!(payload("npc")["reasoning"], json!({"effort":"medium"}));
    assert_eq!(settings.get()["gm_reasoning_effort"], "persistent");
    client.set_model("no-levels");
    assert_eq!(payload("gm")["reasoning"], json!({"context":"all_turns"}));
    catalog.update(&[json!({"id":"optional","supported_reasoning_efforts":["none","low"]})]);
    client.set_model("optional");
    settings.update(json!({"gm_reasoning_effort":"none"}).as_object());
    assert_eq!(payload("gm")["reasoning"], json!({"effort":"none"}));
    settings.update(json!({"gm_reasoning_effort":"default"}).as_object());
    assert!(payload("gm").get("reasoning").is_none());
    client.set_model("astra");
    client.set_reasoning_effort("high");
    assert!(payload("gm").get("reasoning").is_none());
    client.set_reasoning_effort("ultra");
    assert_eq!(payload("gm")["reasoning"]["effort"], "ultra");
    catalog.update(&[json!({"id":"astra","supported_reasoning_efforts":["low"]})]);
    assert!(payload("gm").get("reasoning").is_none());
}

#[test]
fn game_speed_is_separate_from_effort_and_gated_by_the_active_model() {
    use gml_llm::GameSpeed;
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(Config::from_env());
    let settings = Arc::new(RuntimeSettings::new(&cfg, dir.path().join("settings.json")));
    settings.update(json!({"gm_reasoning_effort":"high"}).as_object());
    let client = CodexClient::new(cfg, settings);
    let catalog = &client.protocols;
    let payload = |role| client.payload(&json!([]), None, Some(true), false, role);
    client.set_model("sol");
    for lite in [true, false] {
        catalog.update(&[
            json!({"id":"sol","additional_speed_tiers":["fast","ultrafast"],"use_responses_lite":lite,
                "supported_reasoning_efforts":["high"]}),
            json!({"id":"astra","additional_speed_tiers":["fast"]}),
        ]);
        assert!(payload("gm").get("service_tier").is_none());
        client.set_game_speed(GameSpeed::Fast);
        assert_eq!(payload("gm")["service_tier"], "priority");
        client.set_game_speed(GameSpeed::Ultrafast);
        assert_eq!(payload("gm")["service_tier"], "ultrafast");
        assert_eq!(payload("gm")["reasoning"]["effort"], "high");
        assert!(payload("image_prompt").get("service_tier").is_none());
        assert!(payload("compact").get("service_tier").is_none());
        client.set_model("astra");
        assert!(payload("gm").get("service_tier").is_none());
        client.set_model("sol");
        catalog.update(&[json!({"id":"sol","additional_speed_tiers":["fast"]})]);
        assert!(payload("gm").get("service_tier").is_none());
        client.set_game_speed(GameSpeed::Standard);
    }
}
