//! Self-signed TLS for LAN HTTPS — port of `tls_cert.py` to `rcgen`.
//!
//! Browsers expose the microphone only in a secure context (https / localhost),
//! so phone/tablet voice dictation over the LAN needs HTTPS. We generate a
//! long-lived self-signed cert (SANs = `localhost` + the machine's local IPv4
//! addresses) and cache it under a `.tls` dir, exactly like the Python helper.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair, SanType};
use tokio_rustls::TlsAcceptor;

pub struct LanTls(TlsAcceptor);

impl LanTls {
    pub fn new(cert_dir: &Path) -> std::io::Result<Self> {
        let addresses: Vec<_> = local_ips()
            .into_iter()
            .filter(|ip| match ip {
                IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
                IpAddr::V6(_) => false,
            })
            .collect();
        acceptor(ensure_certificate(&cert_dir.join("lan"), &addresses)).map(Self)
    }

    pub async fn serve(
        self,
        listener: tokio::net::TcpListener,
        router: axum::Router,
    ) -> std::io::Result<()> {
        super::serve_with_tls(listener, router, self.0, false).await
    }
}

pub(super) fn acceptor(pair: Result<(PathBuf, PathBuf), TlsError>) -> std::io::Result<TlsAcceptor> {
    let (cert, key) = pair.map_err(std::io::Error::other)?;
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(super::load_certs(&cert)?, super::load_key(&key)?)
        .map_err(std::io::Error::other)?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(std::sync::Arc::new(config)))
}

/// Errors raised while preparing the self-signed cert.
#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("tls io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("rcgen error: {0}")]
    Rcgen(#[from] rcgen::Error),
}

/// `local_ips()` — `127.0.0.1` plus every local address `local-ip-address`
/// reports. Sorted + deduped (like the Python `sorted(set(...))`).
pub fn local_ips() -> Vec<IpAddr> {
    let mut ips: std::collections::BTreeSet<IpAddr> = std::collections::BTreeSet::new();
    ips.insert("127.0.0.1".parse().unwrap());
    if let Ok(list) = local_ip_address::list_afinet_netifas() {
        for (_name, ip) in list {
            ips.insert(ip);
        }
    }
    if let Ok(ip) = local_ip_address::local_ip() {
        ips.insert(ip);
    }
    ips.into_iter().collect()
}

/// `lan_ipv4()` — local IPv4 addresses that are not loopback (for the printed
/// "open from your phone" URLs).
pub fn lan_ipv4() -> Vec<String> {
    local_ips()
        .into_iter()
        .filter_map(|ip| match ip {
            IpAddr::V4(v4) if !v4.is_loopback() => Some(v4.to_string()),
            _ => None,
        })
        .collect()
}

/// `ensure_self_signed(cert_dir)` -> (cert_path, key_path).
///
/// Returns the cached PEM pair if it already exists; otherwise generates a
/// self-signed cert (CN `gm-lab.local`, SAN `localhost` + local IPs) valid for
/// ~10 years and writes both PEMs.
pub fn ensure_self_signed(cert_dir: &Path) -> Result<(PathBuf, PathBuf), TlsError> {
    ensure_certificate(cert_dir, &[])
}

fn covers_addresses(path: &Path, addresses: &[IpAddr]) -> bool {
    let Ok(certs) = super::load_certs(path) else {
        return false;
    };
    let Some(cert) = certs
        .first()
        .and_then(|der| rustls::server::ParsedCertificate::try_from(der).ok())
    else {
        return false;
    };
    addresses
        .iter()
        .all(|ip| rustls::client::verify_server_name(&cert, &(*ip).into()).is_ok())
}

fn ensure_certificate(
    cert_dir: &Path,
    addresses: &[IpAddr],
) -> Result<(PathBuf, PathBuf), TlsError> {
    std::fs::create_dir_all(cert_dir)?;
    let cert_path = cert_dir.join("gmlab-cert.pem");
    let key_path = cert_dir.join("gmlab-key.pem");
    if cert_path.exists()
        && key_path.exists()
        && (addresses.is_empty() || covers_addresses(&cert_path, addresses))
    {
        return Ok((cert_path, key_path));
    }

    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "gm-lab.local");
    params.distinguished_name = dn;

    let mut sans = vec![SanType::DnsName("localhost".try_into()?)];
    for ip in if addresses.is_empty() {
        local_ips()
    } else {
        addresses.to_vec()
    } {
        sans.push(SanType::IpAddress(ip));
    }
    params.subject_alt_names = sans;

    let key_pair = if key_path.exists() {
        KeyPair::from_pem(&std::fs::read_to_string(&key_path)?)?
    } else {
        let key = KeyPair::generate()?;
        std::fs::write(&key_path, key.serialize_pem())?;
        key
    };
    let cert = params.self_signed(&key_pair)?;

    std::fs::write(&cert_path, cert.pem())?;
    Ok((cert_path, key_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::ConnectInfo, routing::get, Router};
    use std::net::SocketAddr;

    #[test]
    fn lan_certificate_tracks_new_addresses_and_keeps_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let first = "192.168.3.2".parse().unwrap();
        let next = "192.168.3.3".parse().unwrap();
        let (cert, key) = ensure_certificate(dir.path(), &[first]).unwrap();
        let original_key = std::fs::read(key.clone()).unwrap();
        let original_cert = std::fs::read(&cert).unwrap();
        assert!(!covers_addresses(&cert, &[next]));
        ensure_certificate(dir.path(), &[first]).unwrap();
        assert_eq!(std::fs::read(&cert).unwrap(), original_cert);
        ensure_certificate(dir.path(), &[first, next]).unwrap();
        assert!(covers_addresses(&cert, &[first, next]));
        assert!(std::fs::read(key).unwrap() == original_key);
    }

    #[tokio::test]
    async fn lan_serves_http_and_https_with_peer_on_one_port() {
        let dir = tempfile::tempdir().unwrap();
        let tls = LanTls::new(dir.path()).unwrap();
        let pem = std::fs::read(dir.path().join("lan/gmlab-cert.pem")).unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .add_root_certificate(reqwest::Certificate::from_pem(&pem).unwrap())
            .build()
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = Router::new().route(
            "/peer",
            get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move { peer.ip().to_string() }),
        );
        let server = tokio::spawn(tls.serve(listener, router));
        for scheme in ["http", "https"] {
            let response = client
                .get(format!("{scheme}://{addr}/peer"))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            assert_eq!(response.text().await.unwrap(), "127.0.0.1");
        }
        server.abort();
    }
}
