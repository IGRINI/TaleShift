use std::collections::{BTreeMap, VecDeque};
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::signature::{UnparsedPublicKey, ED25519};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{localize_http_error_response, play_routes, AppState};

#[cfg(test)]
mod tests;

const TELEGRAM_KEY: &[u8; 32] = b"\xe7\xbf\x03\xa2\xfa\x46\x02\xaf\x45\x80\x70\x3d\x88\xdd\xa5\xbb\
                                   \x59\xf3\x2e\xd8\xb0\x2a\x56\xc1\x87\xfe\x7d\x34\xca\xed\x24\x2d";
const SDK: &str = r#"<script id="taleshift-telegram" src="https://telegram.org/js/telegram-web-app.js?65"></script>"#;
const COOKIE: &str = "__Host-taleshift";
const SESSION_LIFETIME: Duration = Duration::from_secs(12 * 3600);

#[derive(Clone)]
struct Access {
    bot: Option<NonZeroU64>,
    owner: Option<NonZeroU64>,
    public_key: [u8; 32],
    sessions: Arc<Mutex<VecDeque<(Uuid, Instant)>>>,
}

impl Access {
    fn new(bot: Option<NonZeroU64>, owner: Option<NonZeroU64>) -> Self {
        Self {
            bot,
            owner,
            public_key: *TELEGRAM_KEY,
            sessions: Default::default(),
        }
    }

    fn verify(&self, raw: &str, now: u64) -> Option<NonZeroU64> {
        let mut fields = BTreeMap::new();
        for (key, value) in form_urlencoded::parse(raw.as_bytes()) {
            if key.is_empty()
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || value.contains(['\r', '\n'])
                || fields.insert(key, value).is_some()
            {
                return None;
            }
        }
        let signature = fields.remove("signature")?;
        let signature = URL_SAFE_NO_PAD
            .decode(signature.trim_end_matches('='))
            .ok()?;
        fields.remove("hash");
        let mut check = format!("{}:WebAppData", self.bot?);
        for (key, value) in &fields {
            check.push('\n');
            check.push_str(key);
            check.push('=');
            check.push_str(value);
        }
        UnparsedPublicKey::new(&ED25519, self.public_key)
            .verify(check.as_bytes(), &signature)
            .ok()?;
        let issued = fields.get("auth_date")?.parse::<u64>().ok()?;
        if now.saturating_sub(issued) > 300 || issued.saturating_sub(now) > 30 {
            return None;
        }
        #[derive(Deserialize)]
        struct User {
            id: NonZeroU64,
        }
        Some(serde_json::from_str::<User>(fields.get("user")?).ok()?.id)
    }

    fn issue(&self) -> Uuid {
        let id = Uuid::new_v4();
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.len() >= 16 {
            sessions.pop_front();
        }
        sessions.push_back((id, Instant::now()));
        id
    }

    fn authenticated(&self, headers: &HeaderMap) -> bool {
        let Some(id) = headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|line| line.to_str().ok())
            .flat_map(|line| line.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find_map(|(name, value)| (name == COOKIE).then_some(value))
            .and_then(|value| Uuid::parse_str(value).ok())
        else {
            return false;
        };
        self.sessions
            .lock()
            .unwrap()
            .iter()
            .any(|(token, issued)| *token == id && issued.elapsed() < SESSION_LIFETIME)
    }
}

async fn login(State(access): State<Access>, Json(raw): Json<String>) -> Response {
    if access.bot.is_none() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let Some(user) = access.verify(&raw, now.as_secs()) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if access.owner != Some(user) {
        return (StatusCode::FORBIDDEN, Json(json!({ "user_id": user }))).into_response();
    }
    let cookie = format!(
        "{COOKIE}={}; Path=/; Max-Age={}; Secure; HttpOnly; SameSite=None; Partitioned",
        access.issue(),
        SESSION_LIFETIME.as_secs()
    );
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

async fn authorize(State(access): State<Access>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if !access.authenticated(headers) {
        return (
            StatusCode::UNAUTHORIZED,
            [("x-taleshift-session", "expired")],
        )
            .into_response();
    }
    if headers
        .get("sec-fetch-site")
        .is_some_and(|site| site != "same-origin")
        || (!matches!(*request.method(), Method::GET | Method::HEAD)
            && !headers.get("x-taleshift").is_some_and(|v| v == "telegram"))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

async fn index(State(state): State<AppState>) -> Result<Response, StatusCode> {
    let path = state
        .index_html
        .as_ref()
        .as_ref()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let html = tokio::fs::read_to_string(path)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let (prefix, rest) = html
        .split_once("<head>")
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let nonce = Uuid::new_v4().simple();
    let rest = rest.replacen("<script ", &format!(r#"<script nonce="{nonce}" "#), 1);
    let bot_link = std::env::var("GM_TELEGRAM_BOT_USERNAME")
        .ok()
        .filter(|name| {
            !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
        .map(|name| format!(r#"<meta name="taleshift-bot" content="{name}">"#))
        .unwrap_or_default();
    let policy = format!(
        "default-src 'self'; script-src 'nonce-{nonce}' https://telegram.org; \
         style-src 'self' 'unsafe-inline'; font-src 'self' data:; img-src 'self' data: blob:; \
         media-src 'self' blob: data:; object-src 'none'; base-uri 'none'; form-action 'none'; \
         frame-ancestors https://web.telegram.org https://*.telegram.org"
    );
    Ok((
        [(header::CONTENT_SECURITY_POLICY, policy)],
        Html(format!("{prefix}<head>{bot_link}{SDK}{rest}")),
    )
        .into_response())
}

fn upgrade_https(request: &Request) -> Response {
    let hostname = request
        .headers()
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .and_then(|host| host.parse::<axum::http::uri::Authority>().ok());
    if let Some(host) = hostname {
        if matches!(*request.method(), Method::GET | Method::HEAD) && request.uri().path() == "/" {
            return Redirect::permanent(&format!("https://{}/", host.host())).into_response();
        }
    }
    StatusCode::FORBIDDEN.into_response()
}

async fn private_response(request: Request, next: Next) -> Response {
    let forwarded = request.headers().get("x-forwarded-proto");
    if forwarded.is_some_and(|proto| proto != "https") {
        return upgrade_https(&request);
    }
    let secure = forwarded.is_some();
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    if secure {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=86400"),
        );
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store, no-transform"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(
            "default-src 'none'; frame-ancestors 'none'",
        ));
    response
}

pub fn router(state: AppState, bot: Option<NonZeroU64>, owner: Option<NonZeroU64>) -> Router {
    routes(state, Access::new(bot, owner))
}

fn routes(state: AppState, access: Access) -> Router {
    play_routes()
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            crate::package_rules::require_playable,
        ))
        .layer(middleware::from_fn(localize_http_error_response))
        .layer(middleware::from_fn_with_state(access.clone(), authorize))
        .route("/", get(index))
        .with_state(state)
        .route(
            "/telegram/session",
            post(login)
                .with_state(access)
                .layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .layer(middleware::from_fn(private_response))
}
