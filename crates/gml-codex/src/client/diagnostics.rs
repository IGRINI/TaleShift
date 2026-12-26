use std::time::Instant;

use gml_llm::backend::BackendError;
use serde_json::Value;

pub(super) struct RequestLog {
    operation: &'static str,
    started: Instant,
}

impl RequestLog {
    pub(super) fn new(operation: &'static str) -> Self {
        Self {
            operation,
            started: Instant::now(),
        }
    }

    pub(super) fn failure(&self, stage: &str) {
        self.record(stage, None, "unknown");
    }

    pub(super) fn http(&self, status: u16, body: &str) {
        let data = serde_json::from_str(body).unwrap_or(Value::Null);
        self.record("http", Some(status), reason(&data));
    }

    pub(super) fn event(&self, event: &Value) {
        let stage = match event["type"].as_str() {
            Some("response.incomplete") => "response.incomplete",
            Some("response.failed") => "response.failed",
            _ => "stream_error",
        };
        self.record(stage, None, reason(event));
    }

    pub(super) fn transport(&self, stage: &str, error: reqwest::Error) -> BackendError {
        let cause = match () {
            _ if error.is_connect() => {
                crate::transport::retryable_connection(&error).unwrap_or("connection")
            }
            _ if error.is_timeout() => "timeout",
            _ if error.is_decode() => "decode",
            _ if error.is_body() => "body",
            _ if error.is_builder() => "builder",
            _ => "request",
        };
        self.record(stage, error.status().map(|s| s.as_u16()), cause);
        BackendError::new(error)
    }

    fn record(&self, stage: &str, status: Option<u16>, cause: &str) {
        tracing::warn!(
            operation = self.operation,
            stage,
            status,
            cause,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "Codex request failed"
        );
    }
}

fn reason(data: &Value) -> &str {
    [
        "/response/error/code",
        "/response/incomplete_details/reason",
        "/error/code",
        "/code",
        "/error/type",
        "/response/error/type",
    ]
    .iter()
    .filter_map(|path| data.pointer(path)?.as_str())
    .find(|code| {
        matches!(
            *code,
            "context_length_exceeded"
                | "rate_limit_exceeded"
                | "usage_limit_reached"
                | "insufficient_quota"
                | "invalid_request_error"
                | "invalid_api_key"
                | "model_not_found"
                | "server_error"
                | "overloaded"
                | "max_output_tokens"
                | "content_filter"
                | "unsupported_parameter"
                | "invalid_value"
        )
    })
    .unwrap_or("unknown")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_known_reasons_are_logged() {
        assert_eq!(
            reason(&json!({"error":{"message":"private","code":"private"}})),
            "unknown"
        );
        assert_eq!(
            reason(&json!({"error":{"type":"usage_limit_reached"}})),
            "usage_limit_reached"
        );
        assert_eq!(
            reason(&json!({"response":{"error":{"code":"context_length_exceeded"}}})),
            "context_length_exceeded"
        );
        assert_eq!(
            reason(&json!({"response":{"incomplete_details":{"reason":"max_output_tokens"}}})),
            "max_output_tokens"
        );
    }
}
