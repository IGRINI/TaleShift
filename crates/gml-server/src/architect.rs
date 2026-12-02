use crate::Response;
use serde_json::{json, Value};

pub(super) async fn save_error(response: Response, code: &str, mut event: Value) -> Value {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 65536).await;
    let body = bytes
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let reason = body
        .as_ref()
        .and_then(|body| body["error"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("HTTP {status}"));
    tracing::warn!(code, %status, %reason, "architect request failed");
    event["kind"] = json!("architect_error");
    event["code"] = json!(code);
    event["status"] = json!(status.as_u16());
    event["data"] = json!(reason);
    event["reason"] = json!(reason);
    event
}
