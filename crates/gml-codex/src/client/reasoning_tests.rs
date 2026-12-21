use super::*;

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
    let catalog = ModelProtocols::default();
    let client = CodexClient::with_protocols(cfg, settings.clone(), catalog.clone());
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
