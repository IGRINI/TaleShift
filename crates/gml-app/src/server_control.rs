use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use axum::extract::{ConnectInfo, Request};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;

pub(crate) fn bind_host(host: &str, lan: bool) -> Result<IpAddr, String> {
    if lan {
        return Ok(Ipv4Addr::UNSPECIFIED.into());
    }
    let host = host.trim();
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(Ipv4Addr::LOCALHOST.into());
    }
    let address = host
        .parse::<IpAddr>()
        .map_err(|_| format!("invalid GM_HOST '{host}'. Use 127.0.0.1, localhost, or ::1."))?;
    if !address.is_loopback() {
        return Err(format!(
            "refusing external GM_HOST '{host}'. Use --lan to enable private IPv4 access."
        ));
    }
    Ok(address)
}

pub(crate) fn print_lan_urls(port: u16, https: bool) {
    let scheme = if https { "https" } else { "http" };
    let urls: Vec<_> = gml_server::tls::local_ips()
        .into_iter()
        .filter_map(|ip| match ip {
            IpAddr::V4(address) if is_lan_ipv4(address) => {
                Some(format!("{scheme}://{address}:{port}"))
            }
            _ => None,
        })
        .collect();
    if urls.is_empty() {
        println!("TaleShift LAN: No private IPv4 address found.");
    } else {
        println!("TaleShift LAN: {}", urls.join(" "));
    }
}

fn is_lan_ipv4(address: Ipv4Addr) -> bool {
    address.is_private() || address.is_link_local()
}

pub(crate) async fn require_lan_peer(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    match peer.ip() {
        IpAddr::V4(address) if address.is_loopback() || is_lan_ipv4(address) => {
            Ok(next.run(request).await)
        }
        _ => Err(StatusCode::FORBIDDEN),
    }
}

pub(crate) async fn wait_for_shutdown(stop_file: Option<&Path>) {
    let stop_signal = async {
        let Some(path) = stop_file else {
            std::future::pending::<()>().await;
            return;
        };
        while !path.is_file() {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    tokio::select! {
        _ = stop_signal => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bind_accepts_only_loopback_addresses() {
        assert_eq!(
            bind_host("localhost", false),
            Ok(Ipv4Addr::LOCALHOST.into())
        );
        assert!(bind_host("127.0.0.2", false).unwrap().is_loopback());
        assert!(bind_host("::1", false).unwrap().is_loopback());

        for host in ["0.0.0.0", "192.168.1.10", "::", "example.com", ""] {
            assert!(
                bind_host(host, false).is_err(),
                "unexpected bind to {host:?}"
            );
        }
    }

    #[test]
    fn lan_binds_ipv4_independently_of_loopback_host() {
        assert_eq!(bind_host("::1", true), Ok(Ipv4Addr::UNSPECIFIED.into()));
    }

    #[test]
    fn lan_addresses_are_private_or_link_local() {
        for address in [
            [10, 0, 0, 1],
            [172, 16, 0, 1],
            [192, 168, 0, 1],
            [169, 254, 1, 1],
        ] {
            assert!(is_lan_ipv4(address.into()));
        }
        for address in [[8, 8, 8, 8], [172, 32, 0, 1], [127, 0, 0, 1], [0, 0, 0, 0]] {
            assert!(!is_lan_ipv4(address.into()));
        }
    }
}
