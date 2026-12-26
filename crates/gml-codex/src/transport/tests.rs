use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use super::*;

struct Lookup {
    address: SocketAddr,
    stalled: usize,
    calls: AtomicUsize,
}

impl Resolve for Lookup {
    fn resolve(&self, name: Name) -> Resolving {
        assert_eq!(name.as_str(), "codex.test");
        if self.calls.fetch_add(1, Ordering::SeqCst) < self.stalled {
            return Box::pin(std::future::pending());
        }
        let addrs: Addrs = Box::new(std::iter::once(self.address));
        Box::pin(std::future::ready(Ok(addrs)))
    }
}

async fn fixture(stalled: usize) -> (Client, TcpListener, Arc<Lookup>) {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let lookup = Arc::new(Lookup {
        address: server.local_addr().unwrap(),
        stalled,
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
async fn connection_timeouts_repeat_lookup_before_sending_the_turn() {
    let (client, server, lookup) = fixture(2).await;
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

#[tokio::test]
async fn unavailable_models_endpoint_has_a_bounded_connection_budget() {
    assert!(CONNECT_TIMEOUT * (CONNECT_RETRIES + 1) < MODELS_TIMEOUT);
    let (client, _server, lookup) = fixture(usize::MAX).await;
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
        let (client, server, lookup) = fixture(0).await;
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
