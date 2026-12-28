use std::error::Error;
use std::io::ErrorKind;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::{BackendError, DeltaSink};

const MAX_RETRIES: u8 = 3;
const MAX_RETRY_AFTER_SECONDS: u64 = 10;

#[derive(Debug, thiserror::Error)]
#[error("{error}")]
pub struct AttemptError {
    error: BackendError,
    retry: Option<Delay>,
    status: Option<u16>,
}

#[derive(Debug, PartialEq)]
enum Delay {
    Backoff,
    After(Duration),
}

fn backoff(retry: u8, jitter_ms: u64) -> Duration {
    Duration::from_millis((500 << retry.min(2)) + jitter_ms.min(250))
}

impl From<BackendError> for AttemptError {
    fn from(error: BackendError) -> Self {
        Self {
            error,
            retry: None,
            status: None,
        }
    }
}

impl AttemptError {
    pub fn interrupted(message: impl std::fmt::Display) -> Self {
        Self {
            error: BackendError::new(message),
            retry: Some(Delay::Backoff),
            status: None,
        }
    }

    pub fn http(status: u16, retry_after: Option<&str>, error: BackendError) -> Self {
        let retry = match (status, retry_after) {
            (408 | 429 | 500 | 502..=504 | 529, Some(seconds)) => seconds
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|&s| s <= MAX_RETRY_AFTER_SECONDS)
                .map(|s| Delay::After(Duration::from_secs(s))),
            (408 | 500 | 502..=504 | 529, None) => Some(Delay::Backoff),
            _ => None,
        };
        Self {
            error,
            retry,
            status: Some(status),
        }
    }

    pub fn event(event: &Value, error: BackendError) -> Self {
        let code = [
            "/response/error/code",
            "/error/code",
            "/code",
            "/response/error/type",
            "/error/type",
        ]
        .into_iter()
        .find_map(|path| event.pointer(path)?.as_str());
        if (matches!(event["type"].as_str(), Some("error" | "response.failed"))
            || (event["type"].is_null() && event["error"].is_object()))
            && matches!(
                code,
                Some("server_error" | "overloaded" | "service_unavailable")
            )
        {
            Self::interrupted(error)
        } else {
            error.into()
        }
    }
}

/// One budget per model invocation, shared by request and stream failures.
pub struct ResponseAttempt<'a> {
    connector: &'static str,
    sink: &'a mut (dyn DeltaSink + Send),
    emitted: bool,
    retries: u8,
    limit: u8,
}

impl<'a> ResponseAttempt<'a> {
    pub fn new(connector: &'static str, sink: &'a mut (dyn DeltaSink + Send)) -> Self {
        Self {
            connector,
            sink,
            emitted: false,
            retries: 0,
            limit: MAX_RETRIES,
        }
    }

    pub fn with_limit(mut self, retries: u8) -> Self {
        self.limit = retries.min(MAX_RETRIES);
        self
    }

    pub async fn retry(&mut self, failure: AttemptError) -> Result<(), BackendError> {
        let Some(delay) = failure.retry else {
            return Err(failure.error);
        };
        if (self.emitted && !self.sink.reset_attempt()) || self.retries >= self.limit {
            return Err(failure.error);
        }
        let delay = match delay {
            Delay::Backoff => {
                let jitter = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .subsec_nanos() as u64
                    % 251;
                backoff(self.retries, jitter)
            }
            Delay::After(delay) => delay,
        };
        self.retries += 1;
        tracing::warn!(
            connector = self.connector,
            status = failure.status,
            retry = self.retries,
            delay_ms = delay.as_millis(),
            partial = self.emitted,
            "Retrying interrupted model response"
        );
        self.emitted = false;
        tokio::time::sleep(delay).await;
        Ok(())
    }
}

impl DeltaSink for ResponseAttempt<'_> {
    fn emit(&mut self, channel: &str, delta: &str) {
        self.emitted = true;
        self.sink.emit(channel, delta);
    }
}

pub fn connection_cause(error: &dyn Error) -> Option<&'static str> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_temporary_failures_with_short_retry_delays_are_eligible() {
        let http =
            |status, after| AttemptError::http(status, after, BackendError::new("fail")).retry;
        for status in [408, 500, 502, 503, 504, 529] {
            assert_eq!(http(status, None), Some(Delay::Backoff));
            assert_eq!(
                http(status, Some("3")),
                Some(Delay::After(Duration::from_secs(3)))
            );
        }
        for status in [400, 401, 403, 404, 409, 422, 501] {
            assert_eq!(http(status, Some("0")), None);
        }
        assert_eq!(http(429, None), None);
        assert_eq!(
            http(429, Some("10")),
            Some(Delay::After(Duration::from_secs(10)))
        );
        for after in ["11", "unknown", "Wed, 21 Oct 2030 07:28:00 GMT"] {
            assert_eq!(http(503, Some(after)), None);
            assert_eq!(http(429, Some(after)), None);
        }
        assert_eq!(backoff(0, 0), Duration::from_millis(500));
        assert_eq!(backoff(1, 0), Duration::from_millis(1000));
        assert_eq!(backoff(2, 250), Duration::from_millis(2250));
        assert_eq!(backoff(9, 999), Duration::from_millis(2250));
    }

    #[test]
    fn response_errors_use_structured_codes_only() {
        let event = |value| AttemptError::event(&value, BackendError::new("server_error")).retry;
        assert_eq!(
            event(json!({"type":"response.failed","response":{"error":{"code":"server_error"}}})),
            Some(Delay::Backoff)
        );
        assert_eq!(
            event(json!({"type":"error","code":"overloaded"})),
            Some(Delay::Backoff)
        );
        assert_eq!(
            event(json!({"type":"response.incomplete","code":"server_error"})),
            None
        );
        assert_eq!(
            event(
                json!({"type":"error","error":{"code":"insufficient_quota","type":"server_error"}})
            ),
            None
        );
        assert_eq!(
            event(json!({"type":"error","message":"server_error"})),
            None
        );
    }

    #[tokio::test]
    async fn irreversible_output_disables_replay() {
        let mut output = String::new();
        let mut sink = |_: &str, text: &str| output.push_str(text);
        let mut attempt = ResponseAttempt::new("fixture", &mut sink);
        attempt.emit("content", "once");
        let error = attempt
            .retry(AttemptError::interrupted("lost"))
            .await
            .unwrap_err();
        assert_eq!(error.0, "lost");
        assert_eq!(output, "once");
    }

    #[tokio::test]
    async fn dropping_the_future_cancels_the_wait_before_a_second_request() {
        let mut calls = 0;
        let result = tokio::time::timeout(Duration::from_millis(20), async {
            let mut sink = crate::NullSink;
            let mut attempt = ResponseAttempt::new("fixture", &mut sink);
            calls += 1;
            attempt
                .retry(AttemptError::interrupted("lost"))
                .await
                .unwrap();
            calls += 1;
        })
        .await;
        assert!(result.is_err());
        assert_eq!(calls, 1);
    }
}
