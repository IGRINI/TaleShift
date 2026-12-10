use std::sync::Arc;

use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use gml_config::{Config, RuntimeSettings};
use gml_llm::{ConnectorRegistry, ModelConnector, NullSink};
use gml_openai_compatible::OpenAICompatConnector;
use serde_json::{json, Value};
use tokio::net::TcpListener;

async fn server(root: &str, bearer: Option<&'static str>, model: &'static str) -> String {
    let authorized = move |headers: &HeaderMap| {
        headers
            .get(header::AUTHORIZATION)
            .map(|h| h.to_str().unwrap())
            == bearer
    };
    let app = Router::new()
        .route(
            &format!("{root}/models"),
            get(move |headers: HeaderMap| async move {
                if !authorized(&headers) {
                    return Err(StatusCode::UNAUTHORIZED);
                }
                Ok(Json(json!({"data": [{"id": model}]})))
            }),
        )
        .route(
            &format!("{root}/chat/completions"),
            post(
                move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    if !authorized(&headers) || body["model"] != model {
                        return StatusCode::BAD_REQUEST.into_response();
                    }
                    if body["stream"] == true {
                        let delta = json!({"choices":[{"delta":{"content":model}}]});
                        return Response::new(format!("data: {delta}\n\ndata: [DONE]\n\n").into());
                    }
                    Json(json!({"choices":[{"message":{"role":"assistant","content":model}}]}))
                        .into_response()
                },
            ),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn settings(dir: &tempfile::TempDir) -> (Arc<Config>, Arc<RuntimeSettings>) {
    let mut cfg = Config::from_env();
    cfg.api_base = "http://127.0.0.1:1/v1".into();
    cfg.api_key = "environment-key".into();
    cfg.model = "initial".into();
    let settings = RuntimeSettings::new(&cfg, dir.path().join("settings.json"));
    (Arc::new(cfg), Arc::new(settings))
}

#[tokio::test]
async fn configured_api_root_serves_discovery_and_existing_clients_across_key_changes() {
    let dir = tempfile::tempdir().unwrap();
    let (cfg, settings) = settings(&dir);
    let connector = Arc::new(OpenAICompatConnector::discover(cfg.clone(), settings.clone()).await);
    let registry = ConnectorRegistry::new();
    registry.register(connector.clone()).unwrap();
    let id = connector.descriptor().id;
    assert!(registry.list_models(&id).await.unwrap()[0].configured_fallback);
    let client = connector.create_backend("gated");
    let first = format!(
        "{}/custom/api",
        server("/custom/api", Some("Bearer test-key"), "gated").await
    );
    let saved = connector
        .configure_endpoint(&first, Some(" test-key "))
        .await
        .unwrap();
    assert_eq!(saved.models[0].id, "gated");
    assert!(!saved.models[0].configured_fallback);
    assert_eq!(registry.default_binding(&id).unwrap().model_id(), "gated");
    assert_eq!(
        serde_json::to_value(connector.endpoint().unwrap()).unwrap(),
        json!({"base_url":first,"has_api_key":true})
    );
    let messages = json!([{"role":"user","content":"hello"}]);
    assert_eq!(
        client
            .chat(&messages, None, None, "gm")
            .await
            .unwrap()
            .content,
        "gated"
    );

    let restored = OpenAICompatConnector::discover(cfg.clone(), settings.clone()).await;
    restored.configure_endpoint(&first, None).await.unwrap();
    let rejected = connector
        .configure_endpoint(&first, Some(""))
        .await
        .unwrap_err();
    assert_eq!(rejected.http_status(), Some(401));
    assert_eq!(
        client
            .chat(&messages, None, None, "gm")
            .await
            .unwrap()
            .content,
        "gated"
    );

    let second = format!("{}/api", server("/v1", None, "local").await);
    connector.configure_endpoint(&second, None).await.unwrap();
    assert_eq!(registry.default_binding(&id).unwrap().model_id(), "local");
    assert!(!connector.endpoint().unwrap().has_api_key);
    assert_eq!(client.model(), "gated");
    client.set_model("local");
    assert_eq!(
        client
            .chat_stream(&messages, None, None, "gm", &mut NullSink)
            .await
            .unwrap()
            .content,
        "local"
    );
    let restored = OpenAICompatConnector::discover(cfg, settings).await;
    assert_eq!(restored.list_models().await.unwrap()[0].id, "local");
    assert!(!restored.endpoint().unwrap().has_api_key);
    let fresh = restored.create_backend("local");
    assert_eq!(
        fresh
            .chat(&messages, None, None, "gm")
            .await
            .unwrap()
            .content,
        "local"
    );
}

#[tokio::test]
async fn empty_key_overrides_the_environment_on_the_same_url() {
    let dir = tempfile::tempdir().unwrap();
    let (cfg, _) = settings(&dir);
    let mut cfg = (*cfg).clone();
    cfg.api_base = format!("{}/gateway", server("/gateway/v1", None, "anonymous").await);
    let settings = Arc::new(RuntimeSettings::new(&cfg, dir.path().join("settings.json")));
    let cfg = Arc::new(cfg);
    let connector = OpenAICompatConnector::discover(cfg.clone(), settings.clone()).await;
    assert!(connector.endpoint().unwrap().has_api_key);
    let saved = connector
        .configure_endpoint(&format!("{}/", cfg.api_base), Some("  "))
        .await
        .unwrap();
    assert_eq!(saved.models[0].id, "anonymous");
    let restored = OpenAICompatConnector::discover(cfg, settings).await;
    assert!(!restored.endpoint().unwrap().has_api_key);
    assert_eq!(restored.default_model_id(), "anonymous");
}
