use std::io::ErrorKind;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use super::*;

struct Lookup {
    address: SocketAddr,
    failures: usize,
    failure: Option<ErrorKind>,
    calls: AtomicUsize,
}

impl Resolve for Lookup {
    fn resolve(&self, name: Name) -> Resolving {
        assert_eq!(name.as_str(), "codex.test");
        if self.calls.fetch_add(1, Ordering::SeqCst) < self.failures {
            if let Some(kind) = self.failure {
                return Box::pin(std::future::ready(Err(std::io::Error::from(kind).into())));
            }
            return Box::pin(std::future::pending());
        }
        let addrs: Addrs = Box::new(std::iter::once(self.address));
        Box::pin(std::future::ready(Ok(addrs)))
    }
}

async fn fixture(
    failures: usize,
    failure: Option<ErrorKind>,
) -> (Client, TcpListener, Arc<Lookup>) {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let lookup = Arc::new(Lookup {
        address: server.local_addr().unwrap(),
        failures,
        failure,
        calls: AtomicUsize::new(0),
    });
    let client = provider("codex.test")
        .no_proxy()
        .dns_resolver(lookup.clone())
        .connect_timeout(Duration::from_millis(100))
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    (client, server, lookup)
}

async fn response(server: TcpListener, reply: &'static [u8]) {
    let (stream, _) = tokio::time::timeout(Duration::from_secs(2), server.accept())
        .await
        .unwrap()
        .unwrap();
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    assert_eq!(line, "POST /responses HTTP/1.1\r\n");
    loop {
        line.clear();
        assert!(stream.read_line(&mut line).await.unwrap() > 0);
        if line == "\r\n" {
            break;
        }
    }
    let mut body = [0; 4];
    stream.read_exact(&mut body).await.unwrap();
    assert_eq!(&body, b"turn");
    stream.get_mut().write_all(reply).await.unwrap();
}

#[tokio::test]
async fn timeouts_and_early_connection_losses_repeat_lookup_before_sending_the_turn() {
    for failure in [
        None,
        Some(ErrorKind::ConnectionReset),
        Some(ErrorKind::UnexpectedEof),
    ] {
        let (client, server, lookup) = fixture(2, failure).await;
        let send = client
            .post("http://codex.test/responses")
            .body("turn")
            .send();
        let (result, ()) = tokio::join!(
            send,
            response(server, b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
        );
        assert!(result.unwrap().status().is_success());
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 3);
    }
}

#[tokio::test]
async fn closed_tls_handshakes_retry_without_posting_a_turn() {
    let (client, server, lookup) = fixture(0, None).await;
    let close_during_handshake = async {
        for _ in 0..=CONNECT_RETRIES {
            let (mut socket, _) = server.accept().await.unwrap();
            let mut record = [0; 5];
            socket.read_exact(&mut record).await.unwrap();
            assert_eq!(record[0], 22);
            let length = u16::from_be_bytes([record[3], record[4]]) as usize;
            socket.read_exact(&mut vec![0; length]).await.unwrap();
            socket.shutdown().await.unwrap();
        }
    };
    let send = client
        .post("https://codex.test/responses")
        .body("turn")
        .send();
    let (result, closed) = tokio::join!(
        send,
        tokio::time::timeout(Duration::from_secs(3), close_during_handshake)
    );
    let error = result.unwrap_err();
    assert!(error.is_connect() && !error.is_timeout());
    assert!(retryable_send(&error, Duration::from_millis(1500)));
    assert!(!retryable_send(&error, CONNECT_TIMEOUT));
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 3);
    closed.unwrap();
}

#[tokio::test]
async fn connection_validation_failures_are_final() {
    for kind in [ErrorKind::InvalidData, ErrorKind::PermissionDenied] {
        let (client, _server, lookup) = fixture(usize::MAX, Some(kind)).await;
        let err = client
            .get("http://codex.test/models")
            .send()
            .await
            .unwrap_err();
        assert!(err.is_connect());
        assert!(!retryable_send(&err, Duration::ZERO));
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn unavailable_models_endpoint_has_a_bounded_connection_budget() {
    assert!(CONNECT_TIMEOUT * (CONNECT_RETRIES + 1) < MODELS_TIMEOUT);
    let (client, _server, lookup) = fixture(usize::MAX, None).await;
    let error = client
        .get("http://codex.test/models")
        .send()
        .await
        .unwrap_err();
    assert!(error.is_timeout() && error.is_connect());
    assert_eq!(lookup.calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn provider_errors_and_drops_after_sending_never_replay_the_turn() {
    for (reply, status) in [
        (
            &b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n"[..],
            Some(401),
        ),
        (
            b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\n\r\n",
            Some(503),
        ),
        (b"", None),
        (
            b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\npartial",
            Some(200),
        ),
    ] {
        let (client, server, lookup) = fixture(0, None).await;
        let send = client
            .post("http://codex.test/responses")
            .body("turn")
            .send();
        let (result, ()) = tokio::join!(send, response(server, reply));
        assert_eq!(result.as_ref().ok().map(|r| r.status().as_u16()), status);
        if status == Some(200) {
            assert!(result.unwrap().bytes().await.is_err());
        }
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 1);
    }
}
