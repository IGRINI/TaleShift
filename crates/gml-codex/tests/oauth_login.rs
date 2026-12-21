use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

use gml_codex::CodexConnector;
use gml_config::{Config, RuntimeSettings};
use gml_llm::{ConnectorAuthStart, ConnectorAuthStatus, ModelConnector};
use tokio::time::{sleep, timeout};

fn start_url(start: ConnectorAuthStart) -> reqwest::Url {
    let ConnectorAuthStart::Browser { authorization_url } = start else {
        panic!("missing browser authorization URL");
    };
    reqwest::Url::parse(&authorization_url).unwrap()
}

fn param(url: &reqwest::Url, key: &str) -> String {
    url.query_pairs()
        .find(|(k, _)| k == key)
        .unwrap()
        .1
        .into_owned()
}

async fn released(port: u16) {
    timeout(Duration::from_secs(2), async {
        while TcpListener::bind(("127.0.0.1", port)).is_err() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("callback listener must stop when login is cancelled");
}

#[tokio::test(flavor = "current_thread")]
async fn login_returns_immediately_and_can_be_cancelled_without_revoking_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    std::env::set_var("GM_CODEX_CREDENTIAL_PATH", &path);
    let credential = r#"{"access_token":"saved-fixture","account_id":"original"}"#;
    std::fs::write(&path, credential).unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut config = Config::from_env();
    config.codex_auto_open_browser = false;
    config.codex_auth_port = port.into();
    let settings = RuntimeSettings::new(&config, dir.path().join("settings.json"));
    let connector = CodexConnector::new(Arc::new(config), Arc::new(settings));
    let login = || connector.start_auth("chatgpt", Some("en"));
    let first = start_url(
        timeout(Duration::from_secs(2), login())
            .await
            .unwrap()
            .unwrap(),
    );
    assert_eq!(first.host_str(), Some("auth.openai.com"));
    assert_eq!(
        param(&first, "redirect_uri"),
        format!("http://localhost:{port}/auth/callback")
    );
    assert_eq!(start_url(login().await.unwrap()), first);
    assert!(matches!(
        connector.auth_status().await.unwrap(),
        ConnectorAuthStatus::Pending { .. }
    ));
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let res = http
        .get(format!("{base}/favicon.ico"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404);
    let res = http
        .get(format!("{base}/auth/callback?state=stale&code=ignored"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    assert!(matches!(
        connector.auth_status().await.unwrap(),
        ConnectorAuthStatus::Pending { .. }
    ));
    timeout(Duration::from_secs(2), connector.cancel_auth())
        .await
        .unwrap()
        .unwrap();
    released(port).await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), credential);
    assert!(matches!(
        connector.auth_status().await.unwrap(),
        ConnectorAuthStatus::SignedIn { .. }
    ));
    let second = start_url(login().await.unwrap());
    assert_ne!(param(&first, "state"), param(&second, "state"));
    let res = http
        .get(format!("{base}/auth/callback"))
        .query(&[
            ("error", "access_denied"),
            ("state", &param(&second, "state")),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    assert!(res
        .text()
        .await
        .unwrap()
        .contains("Codex authorization failed"));
    released(port).await;
    assert!(matches!(
        connector.auth_status().await.unwrap(),
        ConnectorAuthStatus::Expired { message: Some(_) }
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), credential);
    let _ = start_url(login().await.unwrap());
    connector.cancel_auth().await.unwrap();
    released(port).await;
}
