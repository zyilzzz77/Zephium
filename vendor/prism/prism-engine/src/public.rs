//! Zephium patch: files a web page names ([`crate::DownloadRequest::public_only`]).
//!
//! A page's script picks the address, so it may only lead to a public `https` server: neither
//! the address itself, nor what its name resolves to, nor any redirect may be a loopback,
//! private or link-local one. Downloads the person starts themselves are never held to this.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::Url;

use crate::error::EngineError;

/// The address was not a public `https` one.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("the address is not on the public web")]
pub(crate) struct NotPublic;

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    // 198.18.0.0/15 stays allowed: VPN and proxy clients answer DNS with it for public names.
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || a == 0
        || a >= 240
        // Shared address space behind a provider's NAT.
        || (a == 100 && (64..128).contains(&b)))
}

/// Whether `ip` is an address on the public internet.
pub fn is_public_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public_v4(v4);
            }
            let s = v6.segments();
            if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                // NAT64: the last 32 bits are the IPv4 address it leads to.
                let [a, b] = s[6].to_be_bytes();
                let [c, d] = s[7].to_be_bytes();
                return public_v4(Ipv4Addr::new(a, b, c, d));
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// Whether `url` is `https`, carries no credentials and does not name this computer or a
/// private address. What a name resolves to is checked when connecting.
pub fn is_public_https(url: &Url) -> bool {
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) => is_public_address(ip.into()),
        Some(url::Host::Ipv6(ip)) => is_public_address(ip.into()),
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            !name.is_empty() && name != "localhost" && !name.ends_with(".localhost")
        }
        None => false,
    }
}

/// Holds one download to the public web. Shared by its workers' clients.
#[derive(Debug, Default)]
pub(crate) struct PublicOnly {
    /// Hosts asked for. A proxy's own name is looked up through the same resolver and may well
    /// be on the local network, so only these are held to public addresses.
    hosts: Mutex<HashSet<String>>,
}

fn host_key(name: &str) -> String {
    name.trim_end_matches('.').to_ascii_lowercase()
}

impl PublicOnly {
    /// Allows a request to `url`, or refuses it.
    pub(crate) fn admit(&self, url: &Url) -> Result<(), NotPublic> {
        if !is_public_https(url) {
            return Err(NotPublic);
        }
        if let Some(host) = url.host_str() {
            self.hosts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(host_key(host));
        }
        Ok(())
    }

    fn holds(&self, name: &str) -> bool {
        self.hosts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&host_key(name))
    }

    /// Follows a redirect only to another public `https` address.
    pub(crate) fn redirects(self: &Arc<Self>, max: usize) -> reqwest::redirect::Policy {
        let guard = self.clone();
        reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > max {
                return attempt.error("too many redirects");
            }
            match guard.admit(attempt.url()) {
                Ok(()) => attempt.follow(),
                Err(e) => attempt.error(e),
            }
        })
    }
}

/// The resolver of a guarded client.
pub(crate) struct PublicResolver(pub(crate) Arc<PublicOnly>);

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let held = self.0.holds(name.as_str());
        Box::pin(async move {
            let mut found: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if held {
                let any = !found.is_empty();
                found.retain(|a| is_public_address(a.ip()));
                if any && found.is_empty() {
                    return Err(NotPublic.into());
                }
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// Whether a failed request was stopped by the guard.
pub(crate) fn stopped(e: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur = Some(e);
    while let Some(c) = cur {
        if c.is::<NotPublic>() {
            return true;
        }
        cur = c.source();
    }
    false
}

impl From<NotPublic> for EngineError {
    fn from(_: NotPublic) -> Self {
        EngineError::NotPublic
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn only_public_addresses_pass() {
        for ip in ["1.1.1.1", "198.18.0.7", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(is_public_address(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "10.0.0.8",
            "172.16.3.4",
            "192.168.1.10",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fc00::1",
            "fe80::1",
            "::ffff:192.168.1.1",
            "64:ff9b::7f00:1",
        ] {
            assert!(!is_public_address(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn only_plain_public_https_urls_pass() {
        for url in ["https://i.redd.it/a.jpg", "https://8.8.8.8/a.jpg"] {
            assert!(is_public_https(&Url::parse(url).unwrap()), "{url}");
        }
        for url in [
            "http://i.redd.it/a.jpg",
            "https://u:p@i.redd.it/a.jpg",
            "https://localhost/a.jpg",
            "https://LOCALHOST./a.jpg",
            "https://nas.localhost/a.jpg",
            "https://127.0.0.1/a.jpg",
            "https://0x7f000001/a.jpg",
            "https://2130706433/a.jpg",
            "https://[::1]/a.jpg",
            "https://192.168.0.2:5001/a.jpg",
        ] {
            assert!(!is_public_https(&Url::parse(url).unwrap()), "{url}");
        }
    }

    #[tokio::test]
    async fn a_name_that_resolves_to_this_computer_is_refused_only_when_asked_for() {
        let guard = Arc::new(PublicOnly::default());
        let resolver = PublicResolver(guard.clone());
        // Not a host of the download (a proxy's name): left alone.
        assert!(
            resolver
                .resolve(Name::from_str("localhost").unwrap())
                .await
                .is_ok()
        );
        guard.hosts.lock().unwrap().insert("localhost".into());
        let refused = resolver.resolve(Name::from_str("localhost").unwrap()).await;
        assert!(stopped(refused.err().unwrap().as_ref()));
    }

    #[tokio::test]
    async fn a_redirect_to_a_private_address_is_not_followed() {
        use crate::http::client::{ClientSpec, base_tls_config, build_client};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for to in [
            "https://127.0.0.1:9/x.jpg",
            "https://192.168.1.1/x.jpg",
            "http://example.com/x.jpg",
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let at = listener.local_addr().unwrap();
            tokio::spawn(async move {
                let (mut s, _) = listener.accept().await.unwrap();
                let _ = s.read(&mut [0u8; 2048]).await;
                let answer =
                    format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n");
                let _ = s.write_all(answer.as_bytes()).await;
            });
            let client = build_client(&ClientSpec {
                proxy: crate::request::ProxyConfig::None,
                http: crate::request::HttpPreference::Http1Only,
                connect_timeout: std::time::Duration::from_secs(5),
                read_timeout: std::time::Duration::from_secs(5),
                user_agent: "t".into(),
                tls: base_tls_config().unwrap(),
                pool_max_idle: 1,
                public_only: Some(Arc::new(PublicOnly::default())),
            })
            .unwrap();
            let e = client
                .get(format!("http://{at}/"))
                .send()
                .await
                .unwrap_err();
            assert!(stopped(&e), "{to}: {e:?}");
        }
    }
}
