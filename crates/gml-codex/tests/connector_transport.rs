use std::sync::Arc;
use std::time::Duration;

use gml_codex::CodexConnector;
use gml_config::{Config, RuntimeSettings};
use gml_llm::ModelConnector;
use serde_json::json;
use tiny_http::{Header, Request, Response, Server};

fn request(server: &Server) -> Request {
    server
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap()
}

fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

#[tokio::test]
async fn overlapping_catalog_reads_share_one_request_and_only_connections_cross_chats() {
    let tmp = tempfile::tempdir().unwrap();
    let credential = tmp.path().join("codex.json");
    std::fs::write(&credential, r#"{"access_token":"fixture"}"#).unwrap();
    std::env::set_var("GM_CODEX_CREDENTIAL_PATH", credential);
    let server = Server::http("127.0.0.1:0").unwrap();
    let mut cfg = Config::from_env();
    cfg.codex_base_url = format!("http://{}/codex", server.server_addr());
    let settings = RuntimeSettings::new(&cfg, tmp.path().join("settings.json"));
    let connector = CodexConnector::new(Arc::new(cfg), Arc::new(settings));
    let first = connector.create_backend("gpt-5.4-mini");
    let second = connector.create_backend("gpt-5.4-mini");
    let ids = [first.session_id(), second.session_id()];
    assert_ne!(ids[0], ids[1]);
    let provider = std::thread::spawn(move || {
        let failed = request(&server);
        assert!(failed.url().starts_with("/codex/models?"));
        let socket = *failed.remote_addr().unwrap();
        let retry = Header::from_bytes("Retry-After", "0").unwrap();
        failed
            .respond(Response::empty(503).with_header(retry.clone()))
            .unwrap();
        for _ in 0..3 {
            let req = request(&server);
            assert!(req.url().starts_with("/codex/models?"));
            req.respond(Response::empty(503).with_header(retry.clone()))
                .unwrap();
        }
        let interrupted = request(&server);
        assert!(interrupted.url().starts_with("/codex/models?"));
        interrupted
            .respond(Response::from_string(r#"{"models":["#))
            .unwrap();
        for id in ["first", "updated"] {
            let req = request(&server);
            assert_eq!(req.remote_addr(), Some(&socket));
            assert!(req.url().starts_with("/codex/models?"));
            let data = json!({"models":[{"slug":id}]});
            req.respond(Response::from_string(data.to_string()))
                .unwrap();
        }
        for id in ids {
            let req = request(&server);
            assert_eq!(req.remote_addr(), Some(&socket));
            assert_eq!(req.url(), "/codex/responses");
            assert_eq!(header(&req, "Session-Id"), Some(id.as_str()));
            assert_eq!(header(&req, "X-Codex-Turn-State"), None);
            let reply = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"OK\"}\n\n\
                         data: {\"type\":\"response.completed\",\"response\":{}}\n\n";
            let turn = Header::from_bytes("x-codex-turn-state", "private-turn").unwrap();
            req.respond(Response::from_string(reply).with_header(turn))
                .unwrap();
        }
    });

    let (a, b) = tokio::join!(connector.list_models(), connector.list_models());
    assert_eq!(a.unwrap_err(), b.unwrap_err());
    let (a, b, c) = tokio::join!(
        connector.list_models(),
        connector.list_models(),
        connector.list_models()
    );
    for result in [a, b, c] {
        assert_eq!(result.unwrap()[0].id, "first");
    }
    assert_eq!(connector.list_models().await.unwrap()[0].id, "updated");
    for backend in [first, second] {
        let messages = json!([{"role":"user","content":"Hello"}]);
        let answer = backend.chat(&messages, None, None, "gm").await.unwrap();
        assert_eq!(answer.content, "OK");
    }
    provider.join().unwrap();
}
