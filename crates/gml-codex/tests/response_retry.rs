use std::sync::Arc;
use std::time::Duration;

use gml_codex::CodexClient;
use gml_config::{Config, RuntimeSettings};
use gml_llm::{Backend, DeltaSink};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

static CREDENTIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn fixture(scheme: &str) -> (tempfile::TempDir, TcpListener, CodexClient) {
    let tmp = tempfile::tempdir().unwrap();
    let credential = tmp.path().join("credential.json");
    std::fs::write(&credential, r#"{"access_token":"fixture"}"#).unwrap();
    std::env::set_var("GM_CODEX_CREDENTIAL_PATH", &credential);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut cfg = Config::from_env();
    cfg.codex_base_url = format!("{scheme}://{}/codex", listener.local_addr().unwrap());
    let settings = RuntimeSettings::new(&cfg, tmp.path().join("settings.json"));
    let client = CodexClient::new(Arc::new(cfg), Arc::new(settings));
    (tmp, listener, client)
}

async fn request(listener: &TcpListener, state: Option<&str>) -> (TcpStream, Vec<u8>) {
    let (stream, _) = tokio::time::timeout(Duration::from_secs(8), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut headers).await.unwrap() > 0);
    }
    assert!(headers.starts_with("POST /codex/responses "));
    let header = |name| {
        headers
            .lines()
            .filter_map(|s| s.split_once(": "))
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    };
    assert_eq!(header("x-codex-turn-state"), state);
    let mut body = vec![0; header("content-length").unwrap().parse().unwrap()];
    reader.read_exact(&mut body).await.unwrap();
    (reader.into_inner(), body)
}

async fn respond(mut stream: TcpStream, status: u16, state: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nRetry-After: 0\r\nx-codex-turn-state: {state}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await.unwrap();
}

#[derive(Default)]
struct Draft {
    text: String,
    resets: usize,
}

impl DeltaSink for Draft {
    fn emit(&mut self, _: &str, delta: &str) {
        self.text.push_str(delta);
    }

    fn reset_attempt(&mut self) -> bool {
        self.text.clear();
        self.resets += 1;
        true
    }
}

#[tokio::test]
async fn slow_handshake_failure_still_retries_the_model_call() {
    let _guard = CREDENTIAL.lock().await;
    let (_tmp, listener, client) = fixture("https").await;
    let messages = json!([{"role":"user","content":"Hello"}]);
    let reconnect = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        assert_eq!(socket.read_u8().await.unwrap(), 22);
        tokio::time::sleep(Duration::from_millis(6900)).await;
        drop(socket);
        let (mut retry, _) = listener.accept().await.unwrap();
        assert_eq!(retry.read_u8().await.unwrap(), 22);
    };
    tokio::select! {
        _ = client.chat(&messages, None, None, "gm") => panic!("model call ended before reconnecting"),
        result = tokio::time::timeout(Duration::from_secs(12), reconnect) => result.unwrap(),
    }
    assert!(client.call_log().is_empty());
}

#[tokio::test]
async fn replay_keeps_payload_and_turn_state_but_discards_partial_text_and_tools() {
    let _guard = CREDENTIAL.lock().await;
    let (_tmp, listener, client) = fixture("http").await;
    let provider = tokio::spawn(async move {
        let (socket, _) = request(&listener, None).await;
        respond(
            socket,
            200,
            "first",
            "data: {\"type\":\"response.completed\"}\n\n",
        )
        .await;
        let (socket, body) = request(&listener, Some("first")).await;
        drop(socket);
        for (status, state, reply) in [
            (200, "abandoned", "data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n\
                data: {\"type\":\"response.output_item.added\",\"item\":{\"type\":\"function_call\",\"name\":\"roll_dice\"}}\n\n"),
            (503, "failed", ""),
            (200, "second", "data: {\"type\":\"response.output_text.delta\",\"delta\":\"fresh\"}\n\n\
                data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"output_tokens\":9}}}"),
        ] {
            let (socket, payload) = request(&listener, Some("first")).await;
            assert_eq!(body, payload);
            respond(socket, status, state, reply).await;
        }
        let (socket, _) = request(&listener, Some("second")).await;
        respond(
            socket,
            200,
            "third",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"{}\"}\n\ndata: [DONE]",
        )
        .await;
    });
    let messages = json!([{"role":"user","content":"Hello"}]);
    client.chat(&messages, None, None, "gm").await.unwrap();
    let mut sink = Draft::default();
    let result = client
        .chat_stream(&messages, None, None, "gm", &mut sink)
        .await
        .unwrap();
    assert_eq!(result.content, "fresh");
    assert_eq!(sink.text, "fresh");
    assert_eq!(sink.resets, 1);
    assert!(result.calls.is_empty());
    assert_eq!(result.stats["eval_count"], 9);
    assert_eq!(client.call_log().len(), 2);
    client.chat_json(&messages, None, "npc").await.unwrap();
    provider.await.unwrap();
}

#[tokio::test]
async fn request_and_stream_failures_share_a_limit_and_final_errors_are_not_replayed() {
    let _guard = CREDENTIAL.lock().await;
    let (_tmp, listener, client) = fixture("http").await;
    let provider = tokio::spawn(async move {
        for (status, reply) in [
            (200, "data: {\"type\":\"response.created\"}\n\n"),
            (503, ""),
            (429, ""),
            (504, "last"),
            (400, "bad parameter"),
            (401, "unauthorized"),
            (200, "data: {\"type\":\"response.incomplete\",\"message\":\"max tokens\"}\n\n"),
            (200, "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"invalid_request_error\",\"message\":\"rejected\"}}}\n\n"),
            (200, "data: {\"type\":\"response.output_text.delta\",\"delta\":\"irreversible\"}\n\n"),
        ] {
            let (socket, _) = request(&listener, None).await;
            respond(socket, status, "not-committed", reply).await;
        }
    });
    let messages = json!([{"role":"user","content":"Hi"}]);
    for reason in [
        "504: last",
        "400: bad parameter",
        "401: unauthorized",
        "max tokens",
        "rejected",
    ] {
        let error = client.chat(&messages, None, None, "gm").await.unwrap_err();
        assert!(error.0.contains(reason), "{error}");
    }
    let mut seen = String::new();
    let mut sink = |_: &str, delta: &str| seen.push_str(delta);
    let error = client
        .chat_stream(&messages, None, None, "gm", &mut sink)
        .await
        .unwrap_err();
    assert!(error.0.contains("before completion"));
    assert_eq!(seen, "irreversible");
    assert!(client.call_log().is_empty());
    provider.await.unwrap();
}
