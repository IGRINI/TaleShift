use super::*;
use gml_llm::ImageReference;
use tiny_http::{Response, Server};

fn api(tmp: &tempfile::TempDir, variable: Option<&str>) -> OpenAIImages {
    let mut config = Config::from_env();
    config.image_max_batch = 2;
    config.image_timeout_seconds = 5.0;
    OpenAIImages {
        config: Arc::new(config),
        http: reqwest::Client::new(),
        key: ApiKey::new(
            tmp.path().join("images/auth.json"),
            variable.map(String::from),
        ),
    }
}

fn request() -> ImageGenerationRequest {
    ImageGenerationRequest {
        prompt: "a copper bridge".into(),
        model: Some("gpt-image-1-mini".into()),
        width: Some(1600),
        height: Some(960),
        use_requested_size: false,
        count: 1,
        references: Vec::new(),
    }
}

#[test]
fn image_key_can_be_replaced_and_removed_but_never_overrides_the_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let client = api(&tmp, None);
    assert!(matches!(client.key_source(), KeySource::Missing));
    assert!(client.set_key(Some("bad\nkey")).is_err());
    client.set_key(Some("first-fixture")).unwrap();
    assert!(matches!(client.key_source(), KeySource::File));
    client.set_key(Some("second-fixture")).unwrap();
    let external = api(&tmp, Some("env-fixture"));
    assert!(matches!(external.key_source(), KeySource::Environment));
    assert_eq!(external.key.get().unwrap(), "env-fixture");
    assert!(external.set_key(None).is_err());
    assert!(external.set_key(Some("replacement")).is_err());
    let restored = api(&tmp, None);
    assert_eq!(restored.key.get().unwrap(), "second-fixture");
    restored.set_key(None).unwrap();
    assert!(api(&tmp, None).key.get().is_none());
}

#[tokio::test]
async fn key_api_rejects_missing_key_and_unknown_model_before_network_access() {
    let tmp = tempfile::tempdir().unwrap();
    let client = api(&tmp, None);
    let mut data = request();
    let error = client.generate_images(&data).await.unwrap_err();
    assert_eq!(error.http_status(), Some(401));
    client.set_key(Some("only-for-images")).unwrap();
    data.model = Some("chat-model".into());
    assert!(client
        .generate_images(&data)
        .await
        .unwrap_err()
        .to_string()
        .contains("Unknown"));
    data.model = None;
    data.references = vec![
        ImageReference {
            bytes: vec![1],
            media_type: "image/png".into()
        };
        17
    ];
    assert_eq!(
        client
            .generate_images(&data)
            .await
            .unwrap_err()
            .http_status(),
        Some(400)
    );
}

#[tokio::test]
async fn key_api_posts_json_and_multipart_without_codex_headers_or_raw_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let client = api(&tmp, Some("only-for-images"));
    let server = Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1/images", server.server_addr());
    let mock = std::thread::spawn(move || {
        for step in 0..3 {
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
            assert_eq!(header("Authorization"), Some("Bearer only-for-images"));
            assert!(header("ChatGPT-Account-Id").is_none());
            assert!(header("x-codex-installation-id").is_none());
            if step == 0 {
                assert_eq!(req.url(), "/v1/images/generations");
                let body: Value = serde_json::from_reader(req.as_reader()).unwrap();
                assert_eq!(body["model"], "gpt-image-1-mini");
                assert_eq!(body["size"], "1536x1024");
                assert_eq!(body["prompt"], "a copper bridge");
                assert_eq!(body["n"], 1);
            } else {
                assert_eq!(req.url(), "/v1/images/edits");
                assert!(header("Content-Type")
                    .unwrap()
                    .starts_with("multipart/form-data;"));
                let mut body = String::new();
                req.as_reader().read_to_string(&mut body).unwrap();
                assert_eq!(body.matches("name=\"image[]\"").count(), 2);
                assert!(body.contains("reference-0.png") && body.contains("reference-1.jpg"));
                assert!(body.find("first-ref").unwrap() < body.find("second-ref").unwrap());
                assert!(body.contains("gpt-image-2") && body.contains("1600x960"));
            }
            if step == 2 {
                req.respond(Response::from_string("only-for-images").with_status_code(401))
                    .unwrap();
            } else {
                req.respond(Response::from_string(
                    r#"{"data":[{"b64_json":"iVBORw0KGgo="}]}"#,
                ))
                .unwrap();
            }
        }
    });
    let mut data = request();
    let http = client.request(&data, "gpt-image-1-mini", &base).unwrap();
    let result = send(http, id(), "gpt-image-1-mini", 1).await.unwrap();
    assert_eq!(result.images[0].media_type, "image/png");
    data.references = vec![
        ImageReference {
            bytes: b"first-ref".to_vec(),
            media_type: "image/png".into(),
        },
        ImageReference {
            bytes: b"second-ref".to_vec(),
            media_type: "image/jpeg".into(),
        },
    ];
    data.use_requested_size = true;
    let edit = || client.request(&data, "gpt-image-2", &base).unwrap();
    let result = send(edit(), id(), "gpt-image-2", 1).await.unwrap();
    assert_eq!(result.model, "gpt-image-2");
    let error = send(edit(), id(), "gpt-image-2", 1).await.unwrap_err();
    assert_eq!(error.http_status(), Some(401));
    assert!(!error.to_string().contains("only-for-images"));
    mock.join().unwrap();
}
