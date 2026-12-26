use super::*;
use axum::body::{to_bytes, Body};
use base64::engine::general_purpose::URL_SAFE;
use ring::signature::{Ed25519KeyPair, KeyPair};
use tower::ServiceExt;

fn fixture(owner: u64, now: u64) -> (Access, String) {
    let signer = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let mut access = Access::new(NonZeroU64::new(12345), NonZeroU64::new(owner));
    access
        .public_key
        .copy_from_slice(signer.public_key().as_ref());
    let user = r#"{"id":4567890123,"first_name":"Лея + A&B"}"#;
    let check = format!("12345:WebAppData\nauth_date={now}\nquery_id=launch\nuser={user}");
    let signature = URL_SAFE.encode(signer.sign(check.as_bytes()));
    let data = form_urlencoded::Serializer::new(String::new())
        .append_pair("user", user)
        .append_pair("signature", &signature)
        .append_pair("hash", "ignored")
        .append_pair("query_id", "launch")
        .append_pair("auth_date", &now.to_string())
        .finish();
    (access, data)
}

#[test]
fn checks_bot_user_time_and_canonical_telegram_fields() {
    let (mut access, data) = fixture(4567890123, 500);
    assert_eq!(access.verify(&data, 500), access.owner);
    assert_eq!(access.verify(&data.replace("%3D", ""), 500), access.owner);
    for invalid in [
        data.replace("4567890123", "222"),
        data.replace("launch", "modified"),
        format!("{data}&auth_date=500"),
        format!("{data}&user=second"),
        format!("{data}&signature=other"),
        data.replace("signature=", "missing="),
        String::new(),
    ] {
        assert_eq!(access.verify(&invalid, 500), None);
    }
    assert_eq!(access.verify(&data, 469), None);
    assert_eq!(access.verify(&data, 801), None);
    access.bot = NonZeroU64::new(9999);
    assert_eq!(access.verify(&data, 500), None);
    assert_eq!(
        Access::new(NonZeroU64::new(12345), None).verify(&data, 500),
        None
    );
}

async fn send(
    app: &Router,
    path: &str,
    body: Option<String>,
    cookie: &str,
    client_header: bool,
) -> Response {
    let mut req = Request::builder().uri(path).header(header::COOKIE, cookie);
    if client_header {
        req = req.header("x-taleshift", "telegram");
    }
    let req = if let Some(data) = body {
        req.method("POST")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(data))
    } else {
        req.body(Body::empty())
    };
    app.clone().oneshot(req.unwrap()).await.unwrap()
}

async fn body(response: Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

#[tokio::test]
async fn proxy_upgrades_the_page_and_rejects_plain_http_api_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let app = router(crate::chat_concurrency_tests::state(&tmp), None, None);
    for (path, method, status) in [
        ("/", "GET", StatusCode::PERMANENT_REDIRECT),
        ("/telegram/session", "POST", StatusCode::FORBIDDEN),
        ("/transcript", "GET", StatusCode::FORBIDDEN),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("x-forwarded-proto", "http")
            .header(header::HOST, "game.example.org:80")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), status);
        if status.is_redirection() {
            assert_eq!(
                response.headers()[header::LOCATION],
                "https://game.example.org/"
            );
        }
    }
}

#[tokio::test]
async fn only_the_owner_can_open_the_local_campaign_and_stream_a_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = crate::chat_concurrency_tests::state(&tmp);
    let path = tmp.path().join("index.html");
    std::fs::write(
        &path,
        r#"<html><head><script type="module">play()</script></head></html>"#,
    )
    .unwrap();
    state.index_html = Arc::new(Some(path));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (access, data) = fixture(4567890123, now);
    let app = routes(state.clone(), access.clone());
    let page = send(&app, "/", None, "", false).await;
    let csp = page.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    let nonce = csp
        .split_once("'nonce-")
        .unwrap()
        .1
        .split_once('\'')
        .unwrap()
        .0
        .to_string();
    let page = body(page).await;
    assert!(page.contains(SDK));
    assert!(page.contains(&format!(r#"<script nonce="{nonce}" type="module">"#)));
    assert!(state
        .store
        .active_chat_id(&crate::chat_scope_id())
        .unwrap()
        .is_none());
    for path in [
        "/chats",
        "/chats/id/sync",
        "/state",
        "/turn/active",
        "/transcript",
        "/image-files/run/test.png",
        "/chats/id/atlas",
    ] {
        let response = send(&app, path, None, "__Host-taleshift=fake", true).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(response.headers()["x-taleshift-session"], "expired");
    }
    let session = "/telegram/session";
    let login = Some(serde_json::to_string(&data).unwrap());
    let setup = router(state.clone(), None, None);
    let locked = send(&setup, session, login.clone(), "", true).await;
    assert_eq!(locked.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!locked.headers().contains_key(header::SET_COOKIE));
    let invalid = send(&app, session, Some(r#""user=123""#.into()), "", true).await;
    assert_eq!(invalid.status(), StatusCode::UNAUTHORIZED);
    assert!(!invalid.headers().contains_key(header::SET_COOKIE));
    for owner in [0, 123] {
        let (other, _) = fixture(owner, now);
        let denied = send(
            &routes(state.clone(), other),
            session,
            login.clone(),
            "",
            true,
        )
        .await;
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        assert!(denied.headers().get(header::SET_COOKIE).is_none());
        assert_eq!(body(denied).await, r#"{"user_id":4567890123}"#);
    }
    let response = send(&app, session, login, "", true).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    for flag in [
        "HttpOnly",
        "Secure",
        "SameSite=None",
        "Partitioned",
        "Path=/",
    ] {
        assert!(cookie.contains(flag));
    }
    let cookie = cookie.split(';').next().unwrap();
    for path in [
        "/debug",
        "/settings",
        "/library/reveal",
        "/connectors/id/auth/start",
        "/chats/id/delete",
    ] {
        assert_eq!(
            send(&app, path, None, cookie, true).await.status(),
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let chats = send(&app, "/chats", None, cookie, true).await;
    assert_eq!(chats.status(), StatusCode::OK);
    let list: serde_json::Value = serde_json::from_str(&body(chats).await).unwrap();
    let legacy = json!({"ruleset_id":"dnd_legacy","story_id":"turnvale-murder"}).to_string();
    let denied = send(&app, "/chats", Some(legacy), cookie, true).await;
    assert_eq!(denied.status(), StatusCode::BAD_REQUEST);
    assert!(body(denied).await.contains("ruleset_disabled"));
    let payload = json!({"chat_id":list["active_chat_id"],"text":"Inspect the gate","request_id":"telegram-1"}).to_string();
    let csrf = send(&app, "/turn", Some(payload.clone()), cookie, false).await;
    assert_eq!(csrf.status(), StatusCode::FORBIDDEN);
    let stream = send(&app, "/turn", Some(payload), cookie, true).await;
    assert!(stream.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    assert!(stream.headers()[header::CACHE_CONTROL]
        .to_str()
        .unwrap()
        .contains("no-store"));
    assert!(body(stream).await.contains(r#""kind":"done""#));
    let local = crate::build_router(state);
    assert!(body(send(&local, "/transcript", None, "", false).await)
        .await
        .contains("Inspect the gate"));
    assert!(!body(send(&local, "/", None, "", false).await)
        .await
        .contains(SDK));
    access.sessions.lock().unwrap()[0].1 -= SESSION_LIFETIME;
    assert_eq!(
        send(&app, "/chats", None, cookie, true).await.status(),
        StatusCode::UNAUTHORIZED
    );
}
