use std::error::Error;
use std::io::ErrorKind;
use std::time::Duration;

use gml_config::Config;
use reqwest::{Client, ClientBuilder, Url};

pub(crate) const MODELS_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const CONNECT_RETRIES: u32 = 2;

#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;

#[derive(Clone)]
pub(crate) struct Transport {
    pub api: Client,
    pub auth: Client,
}

impl Transport {
    pub fn new(cfg: &Config) -> Self {
        Self {
            api: client(&cfg.codex_base_url),
            auth: client(crate::oauth::ISSUER),
        }
    }
}

fn client(url: &str) -> Client {
    let builder = match Url::parse(url).ok().as_ref().and_then(Url::host_str) {
        Some("chatgpt.com") => provider("chatgpt.com"),
        Some("auth.openai.com") => provider("auth.openai.com"),
        _ => Client::builder().connect_timeout(Duration::from_secs(20)),
    };
    builder.build().expect("build Codex HTTP client")
}

pub(crate) fn retryable_connection(error: &reqwest::Error) -> Option<&'static str> {
    if !error.is_connect() {
        return None;
    }
    if error.is_timeout() {
        return Some("connect_timeout");
    }
    let mut source = error.source();
    while let Some(cause) = source {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            match io.kind() {
                ErrorKind::InvalidData | ErrorKind::InvalidInput | ErrorKind::PermissionDenied => {
                    return None;
                }
                ErrorKind::ConnectionReset => return Some("connection_reset"),
                ErrorKind::ConnectionAborted => return Some("connection_aborted"),
                ErrorKind::ConnectionRefused => return Some("connection_refused"),
                ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable => {
                    return Some("unreachable");
                }
                ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe => {
                    return Some("connection_closed")
                }
                _ => {}
            }
        }
        source = cause.source();
    }
    Some("connection")
}

fn provider(host: &'static str) -> ClientBuilder {
    let builder = Client::builder().connect_timeout(CONNECT_TIMEOUT);
    #[cfg(windows)]
    let resolver = std::sync::Arc::new(windows::Resolver::new(host));
    #[cfg(windows)]
    let builder = builder.dns_resolver(resolver.clone());
    let retry = reqwest::retry::for_host(host)
        .max_retries_per_request(CONNECT_RETRIES)
        .classify_fn(move |attempt| {
            if attempt.uri().host() != Some(host) {
                return attempt.success();
            }
            if let Some(cause) = attempt
                .error()
                .and_then(|e| e.downcast_ref::<reqwest::Error>())
                .and_then(retryable_connection)
            {
                #[cfg(windows)]
                resolver.refresh();
                tracing::warn!(host, cause, "Retrying Codex connection with a new lookup");
                attempt.retryable()
            } else {
                attempt.success()
            }
        });
    builder.retry(retry)
}
