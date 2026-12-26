use std::net::{Ipv4Addr, SocketAddr, SocketAddrV6};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::time::Instant;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use windows_sys::Win32::Networking::WinSock::{
    FreeAddrInfoExW, GetAddrInfoExW, ADDRINFOEXW, AF_INET, AF_INET6, AI_BYPASS_DNS_CACHE, NS_DNS,
    SOCKADDR_IN, SOCKADDR_IN6, SOCK_STREAM,
};

pub(super) struct Resolver {
    host: &'static str,
    refresh_until: Mutex<Option<Instant>>,
}

impl Resolver {
    pub(super) fn new(host: &'static str) -> Self {
        Self {
            host,
            refresh_until: Mutex::new(None),
        }
    }

    pub(super) fn refresh(&self) {
        let window = super::CONNECT_TIMEOUT * (1 + super::CONNECT_RETRIES);
        *self.refresh_until.lock().expect("Codex resolver lock") = Some(Instant::now() + window);
    }

    fn needs_fresh_lookup(&self, name: &Name) -> bool {
        name.as_str() == self.host
            && self
                .refresh_until
                .lock()
                .expect("Codex resolver lock")
                .is_some_and(|until| Instant::now() < until)
    }
}

impl Resolve for Resolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = self.host;
        let refresh = self.needs_fresh_lookup(&name);
        Box::pin(async move {
            if refresh {
                match tokio::task::spawn_blocking(move || fresh_addresses(host)).await? {
                    Ok(addresses) if !addresses.is_empty() => {
                        return Ok(Box::new(addresses.into_iter()) as Addrs);
                    }
                    Err(code) => tracing::debug!(host, code, "Fresh Codex DNS lookup failed"),
                    _ => {}
                }
            }
            let addresses = tokio::net::lookup_host((name.as_str().to_owned(), 0)).await?;
            Ok(Box::new(addresses) as Addrs)
        })
    }
}

fn fresh_addresses(host: &str) -> Result<Vec<SocketAddr>, i32> {
    let host: Vec<u16> = host.encode_utf16().chain([0]).collect();
    let hints = ADDRINFOEXW {
        ai_flags: AI_BYPASS_DNS_CACHE as i32,
        ai_socktype: SOCK_STREAM,
        ..unsafe { std::mem::zeroed() }
    };
    let mut head = null_mut();
    let mut addresses = Vec::new();
    unsafe {
        let code = GetAddrInfoExW(
            host.as_ptr(),
            null(),
            NS_DNS,
            null(),
            &hints,
            &mut head,
            null(),
            null(),
            None,
            null_mut(),
        );
        if code != 0 {
            return Err(code);
        }
        let mut current = head;
        while let Some(row) = current.as_ref() {
            current = row.ai_next;
            if row.ai_addr.is_null() {
                continue;
            }
            match row.ai_family as u16 {
                AF_INET if row.ai_addrlen >= size_of::<SOCKADDR_IN>() => {
                    let addr = &*row.ai_addr.cast::<SOCKADDR_IN>();
                    let ip = Ipv4Addr::from(addr.sin_addr.S_un.S_addr.to_ne_bytes());
                    addresses.push(SocketAddr::new(ip.into(), 0));
                }
                AF_INET6 if row.ai_addrlen >= size_of::<SOCKADDR_IN6>() => {
                    let addr = &*row.ai_addr.cast::<SOCKADDR_IN6>();
                    addresses.push(SocketAddr::V6(SocketAddrV6::new(
                        addr.sin6_addr.u.Byte.into(),
                        0,
                        0,
                        addr.Anonymous.sin6_scope_id,
                    )));
                }
                _ => {}
            }
        }
        FreeAddrInfoExW(head);
    }
    Ok(addresses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_retries_share_refresh_only_for_the_provider() {
        let resolver = Resolver::new("codex.test");
        let host = "codex.test".parse().unwrap();
        assert!(!resolver.needs_fresh_lookup(&host));
        resolver.refresh();
        assert!(resolver.needs_fresh_lookup(&host));
        assert!(!resolver.needs_fresh_lookup(&"proxy.test".parse().unwrap()));
        assert!(resolver.needs_fresh_lookup(&host));
        *resolver.refresh_until.lock().unwrap() = Some(Instant::now());
        assert!(!resolver.needs_fresh_lookup(&host));
    }

    #[tokio::test]
    async fn fresh_winsock_lookup_preserves_both_ip_families() {
        let resolver = Resolver::new("localhost");
        let _ = resolver
            .resolve("localhost".parse().unwrap())
            .await
            .unwrap();
        for host in ["127.0.0.1", "::1"] {
            let addresses = fresh_addresses(host).unwrap();
            assert_eq!(addresses, vec![SocketAddr::new(host.parse().unwrap(), 0)]);
        }
    }
}
