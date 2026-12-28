use std::{sync::Arc, time::Duration};

use gml_codex::CodexConnector;
use gml_config::{Config, RuntimeSettings};
use gml_llm::ModelConnector;
use serde_json::{json, Value};
use tiny_http::{Header, Response, Server};

#[tokio::test]
async fn restored_chapter_checks_effort_before_sending_recap_and_memory() {
    let tmp = tempfile::tempdir().unwrap();
    let credential = tmp.path().join("codex.json");
    std::fs::write(&credential, r#"{"access_token":"fixture"}"#).unwrap();
    std::env::set_var("GM_CODEX_CREDENTIAL_PATH", credential);
    check_chapter(true).await;
    check_chapter(false).await;
}

async fn check_chapter(catalog_available: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let server = Server::http("127.0.0.1:0").unwrap();
    let mut cfg = Config::from_env();
    cfg.codex_base_url = format!("http://{}/codex", server.server_addr());
    cfg.codex_compact_model.clear();
    let settings = Arc::new(RuntimeSettings::new(&cfg, tmp.path().join("settings.json")));
    settings.update(
        json!({"compact_reasoning_effort":"minimal","compact_reasoning_summary":"auto"})
            .as_object(),
    );
    let connector = CodexConnector::new(Arc::new(cfg), settings.clone());
    let client = connector.create_backend("gpt-6.2-sol");
    let provider = std::thread::spawn(move || {
        let mut catalogs = 0;
        let mut calls = Vec::new();
        while calls.len() < 3 {
            let mut req = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            if req.url().starts_with("/codex/models?") {
                catalogs += 1;
                if !catalog_available {
                    let later = Header::from_bytes("Retry-After", "60").unwrap();
                    req.respond(Response::empty(503).with_header(later))
                        .unwrap();
                    continue;
                }
                let data = json!({"models":[{
                    "slug":"gpt-6.2-sol","supported_reasoning_levels":[{"effort":"low"},"high"]
                }]});
                req.respond(Response::from_string(data.to_string()))
                    .unwrap();
                continue;
            }
            assert_eq!(req.url(), "/codex/responses");
            let body: Value = serde_json::from_reader(req.as_reader()).unwrap();
            let delta = if body.pointer("/text/format/type").is_some() {
                r#"{"title":"Arrival"}"#
            } else {
                "Memory"
            };
            calls.push(body);
            let event = json!({"type":"response.output_text.delta","delta":delta});
            req.respond(Response::from_string(format!(
                "data: {event}\n\ndata: [DONE]\n\n"
            )))
            .unwrap();
        }
        (catalogs, calls)
    });

    let messages = json!([{"role":"user","content":"Arrive"}]);
    let (recap, memory) = tokio::join!(
        client.chat_json(&messages, Some(true), "compact"),
        client.summarize("Arrive", &[])
    );
    assert_eq!(recap.unwrap()["title"], "Arrival");
    assert_eq!(memory.unwrap(), "Memory");
    assert_eq!(settings.get()["compact_reasoning_effort"], "minimal");
    settings.update(json!({"compact_reasoning_effort":"low"}).as_object());
    client.summarize("Continue", &[]).await.unwrap();

    let (catalogs, calls) = provider.join().unwrap();
    for body in &calls[..2] {
        assert_eq!(body["model"], "gpt-6.2-sol");
        assert!(body.get("reasoning").is_none(), "{:?}", body["reasoning"]);
        assert_eq!(body["include"], json!([]));
    }
    assert_eq!(
        calls[2]["reasoning"]["effort"].as_str(),
        catalog_available.then_some("low")
    );
    assert_eq!(catalogs, 1);
}
