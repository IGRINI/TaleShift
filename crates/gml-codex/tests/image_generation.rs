use std::{sync::Arc, time::Duration};

use gml_codex::CodexConnector;
use gml_config::{Config, RuntimeSettings, CODEX_IMAGE_MODEL};
use gml_llm::{ConnectorCapability, ImageGenerationRequest, ImageReference, ModelConnector};
use serde_json::{json, Value};
use tiny_http::{Response, Server};

const PNG: &str = "iVBORw0KGgo=";

fn mock_provider(server: Server) {
    for step in 1..=4 {
        let mut req = server
            .recv_timeout(Duration::from_secs(8))
            .unwrap()
            .unwrap();
        let header = |name: &'static str| {
            req.headers()
                .iter()
                .find(|h| h.field.equiv(name))
                .map(|h| h.value.as_str())
        };
        assert_eq!(header("Authorization"), Some("Bearer fixture"));
        assert_eq!(header("ChatGPT-Account-Id"), Some("test-account"));
        let url = req.url().to_owned();
        let body: Value = serde_json::from_reader(req.as_reader()).unwrap();
        assert_eq!(body["model"], CODEX_IMAGE_MODEL);
        let answer = match step {
            1 => {
                assert_eq!(url, "/codex/images/generations");
                assert_eq!(body["prompt"], "a silver boat");
                assert_eq!(body["size"], "1536x1024");
                assert_eq!(body["n"], 2);
                assert!(body.get("images").is_none());
                json!({"data":[{"b64_json":PNG},{"b64_json":"/9j/"}]}).to_string()
            }
            2 => {
                assert_eq!(url, "/codex/images/edits");
                assert_eq!(body["size"], "auto");
                assert_eq!(
                    body["images"],
                    json!([
                        {"image_url":"data:image/png;base64,AQ=="},
                        {"image_url":"data:image/jpeg;base64,Ag=="}
                    ])
                );
                json!({"data":[{"b64_json":PNG}]}).to_string()
            }
            3 => json!({"data":[{"b64_json":"invalid!"}]}).to_string(),
            _ => {
                req.respond(
                    Response::from_string(r#"{"error":{"message":"quota exceeded"}}"#)
                        .with_status_code(429),
                )
                .unwrap();
                continue;
            }
        };
        req.respond(Response::from_string(answer)).unwrap();
    }
}

#[tokio::test]
async fn oauth_always_uses_the_native_image_endpoint_regardless_of_chat_model() {
    let tmp = tempfile::tempdir().unwrap();
    let credential = tmp.path().join("codex.json");
    std::fs::write(
        &credential,
        r#"{"access_token":"fixture","account_id":"test-account"}"#,
    )
    .unwrap();
    std::env::set_var("GM_CODEX_CREDENTIAL_PATH", credential);
    let server = Server::http("127.0.0.1:0").unwrap();
    let mut cfg = Config::from_env();
    cfg.codex_base_url = format!("http://{}/codex", server.server_addr());
    cfg.image_max_batch = 2;
    cfg.image_timeout_seconds = 5.0;
    let settings = RuntimeSettings::new(&cfg, tmp.path().join("settings.json"));
    settings.update(json!({"tool_choice":"none"}).as_object());
    let connector = CodexConnector::new(Arc::new(cfg), Arc::new(settings));
    assert!(connector
        .descriptor()
        .capabilities
        .contains(&ConnectorCapability::ImageGeneration));
    let thread = std::thread::spawn(move || mock_provider(server));
    let mut request = ImageGenerationRequest {
        prompt: "a silver boat".into(),
        model: Some("legacy-chat-model".into()),
        width: Some(1536),
        height: Some(1024),
        use_requested_size: false,
        count: 2,
        references: vec![],
    };
    let result = connector.generate_images(&request).await.unwrap();
    assert_eq!(result.model, CODEX_IMAGE_MODEL);
    assert_eq!(result.images.len(), 2);
    assert_eq!(result.images[0].media_type, "image/png");
    assert_eq!(result.images[1].media_type, "image/jpeg");
    request.count = 1;
    request.references = vec![
        ImageReference {
            bytes: vec![1],
            media_type: "image/png".into(),
        },
        ImageReference {
            bytes: vec![2],
            media_type: "image/jpeg".into(),
        },
    ];
    assert_eq!(
        connector
            .generate_images(&request)
            .await
            .unwrap()
            .images
            .len(),
        1
    );
    request.model = None;
    assert!(connector
        .generate_images(&request)
        .await
        .unwrap_err()
        .to_string()
        .contains("encoding"));
    assert_eq!(
        connector
            .generate_images(&request)
            .await
            .unwrap_err()
            .http_status(),
        Some(429)
    );
    thread.join().unwrap();
    request.references.resize(6, request.references[0].clone());
    assert!(connector
        .generate_images(&request)
        .await
        .unwrap_err()
        .to_string()
        .contains("up to 5"));
}
