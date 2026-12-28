use std::sync::Mutex;
use std::time::Duration;

use tauri::{ipc::CapabilityBuilder, Manager, Url, WebviewWindow};

const MARKER: &[u8] = br#"<meta name="taleshift-mini" content="1">"#;

#[derive(Default)]
pub struct Server(Mutex<Option<Url>>);

pub fn launcher() -> Url {
    let url = if cfg!(target_os = "windows") {
        "http://tauri.localhost/index.html"
    } else {
        "tauri://localhost/index.html"
    };
    Url::parse(url).unwrap()
}

impl Server {
    pub fn allows(&self, url: &Url) -> bool {
        let home = launcher();
        (url.scheme() == home.scheme()
            && url.host() == home.host()
            && url.port().is_none()
            && matches!(url.path(), "" | "/" | "/index.html"))
            || self.0.lock().unwrap().as_ref() == Some(url)
    }
}

fn endpoint(input: &str) -> Option<Url> {
    let input = input.trim();
    let mut url = if input.contains("://") {
        Url::parse(input)
    } else {
        Url::parse(&format!("http://{input}"))
    }
    .ok()?;
    let host = url.host_str()?;
    if !matches!(url.scheme(), "http" | "https")
        || host == "tauri.localhost"
        || !host
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b".-_:[]".contains(&ch))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return None;
    }
    url.set_query(Some("mini=1"));
    Some(url)
}

async fn probe(url: &Url) -> Result<(), &'static str> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "offline")?;
    let mut response = client
        .get(url.clone())
        .send()
        .await
        .map_err(|_| "offline")?;
    if !response.status().is_success() {
        return Err("unsupported");
    }
    let mut head = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "offline")? {
        head.extend_from_slice(&chunk[..chunk.len().min(4096 - head.len())]);
        if head.windows(MARKER.len()).any(|part| part == MARKER) {
            return Ok(());
        }
        if head.len() == 4096 {
            break;
        }
    }
    Err("unsupported")
}

#[tauri::command]
pub fn server_hint() -> String {
    std::env::var("TALESHIFT_SERVER").unwrap_or_else(|_| {
        let port = std::env::var("GM_PORT")
            .ok()
            .and_then(|port| port.parse::<u16>().ok())
            .unwrap_or(8000);
        format!("http://127.0.0.1:{port}")
    })
}

#[tauri::command]
pub async fn connect(window: WebviewWindow, address: String) -> Result<String, &'static str> {
    let url = endpoint(&address).ok_or("invalid")?;
    probe(&url).await?;
    let server = window.state::<Server>();
    let mut selected = server.0.lock().unwrap();
    if selected.as_ref() != Some(&url) {
        let origin = url.origin().ascii_serialization();
        window
            .add_capability(
                CapabilityBuilder::new("widget")
                    .window("pulse")
                    .local(false)
                    .remote(format!("{origin}/*"))
                    .permission("allow-mini-window"),
            )
            .map_err(|_| "invalid")?;
        *selected = Some(url.clone());
    }
    Ok(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn response(status: &str, body: &str) -> Result<(), &'static str> {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = endpoint(&socket.local_addr().unwrap().to_string()).unwrap();
        let reply = format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nLocation: /wrong\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        std::thread::spawn(move || {
            let (mut client, _) = socket.accept().unwrap();
            let mut request = [0; 1024];
            let read = client.read(&mut request).unwrap();
            assert!(request[..read].starts_with(b"GET /?mini=1 "));
            client.write_all(reply.as_bytes()).unwrap();
        });
        tauri::async_runtime::block_on(probe(&url))
    }

    #[test]
    fn launcher_checks_the_served_interface_before_navigation() {
        let index = include_str!("../../../web/index.html");
        assert_eq!(response("200 OK", index), Ok(()));
        assert_eq!(response("200 OK", "<html>old</html>"), Err("unsupported"));
        assert_eq!(response("302 Found", index), Err("unsupported"));
    }

    #[test]
    fn server_must_be_an_http_origin() {
        for value in ["localhost:8001", "http://localhost:8001/"] {
            assert_eq!(
                endpoint(value).unwrap().as_str(),
                "http://localhost:8001/?mini=1"
            );
        }
        assert!(endpoint("https://example.test").is_some());
        assert!(endpoint("[::1]:8000").is_some());
        for value in [
            "",
            "file:///test",
            "tauri://localhost",
            "https://a:b@host",
            "http://tauri.localhost",
            "http://*.example.com",
            "host/turn",
            "host?token=demo",
            "host#settings",
        ] {
            assert!(endpoint(value).is_none(), "{value}");
        }
    }

    #[test]
    fn tauri_launcher_allows_the_bare_origin_and_rejects_other_pages() {
        let server = Server::default();
        let origin = if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        };
        for path in ["", "/", "/index.html", "/index.html?settings"] {
            assert!(server.allows(&Url::parse(&format!("{origin}{path}")).unwrap()));
        }
        for suffix in [":8080", ".example.org", "/other.html"] {
            assert!(!server.allows(&Url::parse(&format!("{origin}{suffix}")).unwrap()));
        }
    }

    #[test]
    fn only_the_launcher_and_the_selected_page_can_navigate() {
        let server = Server::default();
        let page = endpoint("192.168.1.3:8000").unwrap();
        assert!(server.allows(&launcher()));
        assert!(!server.allows(&page));
        *server.0.lock().unwrap() = Some(page.clone());
        assert!(server.allows(&page));
        assert!(!server.allows(&page.join("/settings").unwrap()));
        assert!(!server.allows(&endpoint("192.168.1.3:8001").unwrap()));
    }
}
