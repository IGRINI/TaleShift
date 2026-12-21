use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gml_config::Config;
use gml_llm::{ConnectorAuthStart, ConnectorAuthStatus};
use tiny_http::{Request, Server};
use tokio::sync::Mutex;
use tokio::task::{spawn_blocking, JoinHandle};

use super::{
    authorize_url, bind_callback_server, callback_html, callback_ui_locale_from_language_tag,
    code_challenge, exchange_code, first, parse_callback, parse_qs, random_url_token,
    resolve_callback_ui_locale, Callback, CallbackUiLocale, CodexCredential, OAuthError,
    OAUTH_TIMEOUT_SECS,
};

#[derive(Default)]
pub(crate) struct LoginFlow(Mutex<Phase>);

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Waiting {
        url: String,
        task: JoinHandle<Result<(), OAuthError>>,
    },
    Failed(String),
}

impl Drop for LoginFlow {
    fn drop(&mut self) {
        if let Phase::Waiting { task, .. } = self.0.get_mut() {
            task.abort();
        }
    }
}

impl LoginFlow {
    pub(crate) async fn start(
        &self,
        http: reqwest::Client,
        cfg: Arc<Config>,
        language: Option<&str>,
    ) -> Result<ConnectorAuthStart, OAuthError> {
        let mut phase = self.0.lock().await;
        if let Phase::Waiting { url, task } = &*phase {
            if !task.is_finished() {
                return Ok(ConnectorAuthStart::Browser {
                    authorization_url: url.clone(),
                });
            }
        }
        let login = Login::begin(&cfg, language).await?;
        let url = login.url.clone();
        let task = tokio::spawn(async move { login.finish(&http, &cfg).await.map(|_| ()) });
        *phase = Phase::Waiting {
            url: url.clone(),
            task,
        };
        Ok(ConnectorAuthStart::Browser {
            authorization_url: url,
        })
    }

    pub(crate) async fn status(&self) -> Option<ConnectorAuthStatus> {
        let mut phase = self.0.lock().await;
        if let Phase::Waiting { task, .. } = &mut *phase {
            if !task.is_finished() {
                return Some(ConnectorAuthStatus::Pending { message: None });
            }
            *phase = match task.await {
                Ok(Ok(())) => Phase::Idle,
                Ok(Err(error)) => Phase::Failed(error.to_string()),
                Err(_) => Phase::Failed("Codex sign-in was interrupted".into()),
            };
        }
        match &*phase {
            Phase::Failed(message) => Some(ConnectorAuthStatus::Expired {
                message: Some(message.clone()),
            }),
            _ => None,
        }
    }

    pub(crate) async fn cancel(&self) {
        let mut phase = self.0.lock().await;
        if let Phase::Waiting { task, .. } = std::mem::take(&mut *phase) {
            task.abort();
            let _ = task.await;
        }
    }
}

struct Listener(Arc<Server>);

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.unblock();
    }
}

pub(super) struct Login {
    url: String,
    listener: Listener,
    redirect_uri: String,
    verifier: String,
    state: String,
    locale: Option<CallbackUiLocale>,
}

impl Login {
    pub(super) async fn begin(cfg: &Config, language: Option<&str>) -> Result<Self, OAuthError> {
        let port = cfg.codex_auth_port;
        let (server, port) = spawn_blocking(move || bind_callback_server(port))
            .await
            .map_err(OAuthError::new)??;
        let redirect_uri = format!("http://localhost:{port}/auth/callback");
        let verifier = random_url_token(32);
        let state = random_url_token(32);
        let url = authorize_url(cfg, &redirect_uri, &code_challenge(&verifier), &state);
        if cfg.codex_auto_open_browser {
            let target = url.clone();
            spawn_blocking(move || {
                if open::that_detached(target).is_err() {
                    eprintln!(
                        "Codex could not open the browser. Use the sign-in link in TaleShift."
                    );
                }
            });
        }
        Ok(Self {
            url,
            listener: Listener(Arc::new(server)),
            redirect_uri,
            verifier,
            state,
            locale: language.and_then(callback_ui_locale_from_language_tag),
        })
    }

    pub(super) async fn finish(
        self,
        http: &reqwest::Client,
        cfg: &Config,
    ) -> Result<CodexCredential, OAuthError> {
        let server = self.listener.0.clone();
        let state = self.state;
        let (request, callback, locale) = spawn_blocking(move || {
            receive(
                &server,
                &state,
                self.locale,
                Duration::from_secs_f64(OAUTH_TIMEOUT_SECS),
            )
        })
        .await
        .map_err(OAuthError::new)??;
        drop(self.listener);
        let result = match callback {
            Ok(callback) => {
                exchange_code(http, cfg, callback, self.redirect_uri, self.verifier).await
            }
            Err(error) => Err(error),
        };
        let success = result.is_ok();
        spawn_blocking(move || reply(request, success, locale));
        result
    }
}

fn receive(
    server: &Server,
    expected: &str,
    requested: Option<CallbackUiLocale>,
    timeout: Duration,
) -> Result<(Request, Result<Callback, OAuthError>, CallbackUiLocale), OAuthError> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let request = server
            .recv_timeout(remaining)
            .map_err(OAuthError::new)?
            .ok_or_else(|| OAuthError::new("Timed out waiting for Codex OAuth callback"))?;
        let locale = resolve_callback_ui_locale(requested, request.headers());
        let (path, query) = request.url().split_once('?').unwrap_or((request.url(), ""));
        if request.method() != &tiny_http::Method::Get || path != "/auth/callback" {
            send_page(request, "404 Not Found", "");
            continue;
        }
        let (callback, error) = parse_callback(request.url());
        let matches = match &callback {
            Some(callback) => callback.state == expected,
            None => first(&parse_qs(query), "state") == Some(expected),
        };
        if !matches {
            reply(request, false, locale);
            continue;
        }
        let result = callback.ok_or_else(|| {
            OAuthError::new(error.unwrap_or_else(|| "Codex authorization failed".into()))
        });
        return Ok((request, result, locale));
    }
}

fn reply(request: Request, success: bool, locale: CallbackUiLocale) {
    let status = if success { "200 OK" } else { "400 Bad Request" };
    send_page(request, status, &callback_html(success, locale));
}

fn send_page(request: Request, status: &str, body: &str) {
    let mut writer = request.into_writer();
    let _ = write!(
        writer,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = writer.flush();
}
