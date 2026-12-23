//! Zephium patch: files a web page names ([`crate::DownloadRequest::public_only`]).
//!
//! A page's script picks the address, so it may only lead to a public `https` server: neither
//! the address itself, nor what its name resolves to, nor any redirect may be a loopback,
//! private or link-local one. Downloads the person starts themselves are never held to this.

use std::collections::HashSet;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::Url;

use crate::error::EngineError;

/// The address was not a public `https` one.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("the address is not on the public web")]
pub(crate) struct NotPublic;

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    // 198.18.0.0/15 stays allowed: VPN and proxy clients answer DNS with it for public names.
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        // Set aside for protocols, some of which lead to this network.
        || (a, b, c) == (192, 0, 0)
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
            let inside = |high: u16, low: u16| {
                let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
                public_v4(Ipv4Addr::new(a, b, c, d))
            };
            if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                // NAT64: the last 32 bits are the IPv4 address it leads to.
                return inside(s[6], s[7]);
            }
            if s[0] == 0x2002 {
                // 6to4: the 32 bits after the prefix are.
                return inside(s[1], s[2]);
            }
            !(v6.is_multicast()
                // This computer, no address, and the older way to write an IPv4 one.
                || s[..6] == [0; 6]
                || (s[0] & 0xfe00) == 0xfc00
                // Link-local, and the site-local it replaced.
                || (s[0] & 0xff80) == 0xfe80
                // NAT64 of the local network, which leads to its own addresses.
                || s[..3] == [0x64, 0xff9b, 1]
                || s[..4] == [0x100, 0, 0, 0]
                // Teredo, and what is set aside for documentation.
                || s[..2] == [0x2001, 0]
                || s[..2] == [0x2001, 0xdb8]
                || (s[0] == 0x3fff && s[1] < 0x1000))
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

type Found = Pin<Box<dyn Future<Output = std::io::Result<Vec<SocketAddr>>> + Send>>;

/// The resolver of a guarded client. The addresses it lets through are the only ones the
/// connection is made to, so what a name answers with later (DNS rebinding) changes nothing.
pub(crate) struct PublicResolver {
    guard: Arc<PublicOnly>,
    lookup: Box<dyn Fn(String) -> Found + Send + Sync>,
}

impl PublicResolver {
    /// Asks the system.
    pub(crate) fn new(guard: Arc<PublicOnly>) -> Self {
        Self::with(guard, |name| {
            Box::pin(async move { Ok(tokio::net::lookup_host((name, 0)).await?.collect()) })
        })
    }

    fn with(
        guard: Arc<PublicOnly>,
        lookup: impl Fn(String) -> Found + Send + Sync + 'static,
    ) -> Self {
        Self {
            guard,
            lookup: Box::new(lookup),
        }
    }
}

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let held = self.guard.holds(name.as_str());
        let asked = (self.lookup)(name.as_str().to_owned());
        Box::pin(async move {
            let mut found = asked.await?;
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
        for ip in [
            "1.1.1.1",
            "192.0.1.1",
            "198.18.0.7",
            "2606:4700::1111",
            "2001:4860:4860::8888",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
            "2002:808:808::1",
        ] {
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
            // Set aside for documentation, protocols and tests.
            "192.0.0.8",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "240.0.0.1",
            // Older ways to write or reach the same private places.
            "::127.0.0.1",
            "::192.168.1.1",
            "fec0::1",
            "64:ff9b:1::a00:1",
            "2002:7f00:1::",
            "2002:c0a8:101::1",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            "2001:db8::1",
            "3fff:fff::1",
            "100::1",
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
        let resolver = PublicResolver::new(guard.clone());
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

    /// A resolver that gives a name each of `answers` in turn, and the last from then on.
    fn answering(guard: &Arc<PublicOnly>, answers: &[&[&str]]) -> PublicResolver {
        let answers: Vec<Vec<SocketAddr>> = answers
            .iter()
            .map(|ips| {
                ips.iter()
                    .map(|ip| SocketAddr::new(ip.parse().unwrap(), 0))
                    .collect()
            })
            .collect();
        let asked = std::sync::atomic::AtomicUsize::new(0);
        PublicResolver::with(guard.clone(), move |_| {
            let n = asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let found = answers[n.min(answers.len() - 1)].clone();
            Box::pin(async move { Ok(found) })
        })
    }

    async fn resolved(resolver: &PublicResolver) -> Result<Vec<String>, bool> {
        resolver
            .resolve(Name::from_str("files.example").unwrap())
            .await
            .map(|found| found.map(|a| a.ip().to_string()).collect())
            .map_err(|e| stopped(e.as_ref()))
    }

    #[tokio::test]
    async fn a_name_is_judged_by_each_answer_it_gets() {
        let guard = Arc::new(PublicOnly::default());
        guard
            .admit(&Url::parse("https://files.example/a.jpg").unwrap())
            .unwrap();
        // Public when first asked, this computer when connecting again.
        let rebinding = answering(
            &guard,
            &[&["8.8.8.8"], &["127.0.0.1"], &["::1", "10.0.0.2"]],
        );
        assert_eq!(resolved(&rebinding).await, Ok(vec!["8.8.8.8".into()]));
        assert_eq!(resolved(&rebinding).await, Err(true));
        assert_eq!(resolved(&rebinding).await, Err(true));
        // Both at once: only the public one is ever connected to.
        let mixed = answering(&guard, &[&["192.168.1.1", "1.1.1.1", "::1"]]);
        assert_eq!(resolved(&mixed).await, Ok(vec!["1.1.1.1".into()]));
    }

    #[tokio::test]
    async fn no_connection_reaches_the_local_network_through_a_name() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let guard = Arc::new(PublicOnly::default());
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(guard.redirects(5))
            .dns_resolver(Arc::new(answering(&guard, &[&["127.0.0.1"]])))
            .build()
            .unwrap();
        let inside = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = inside.local_addr().unwrap().port();

        // Asked for by name.
        guard.hosts.lock().unwrap().insert("files.example".into());
        let asked = client.get(format!("http://files.example:{port}/a.jpg"));
        assert!(stopped(&asked.send().await.unwrap_err()));

        // Reached by the second hop, from a server that may be asked.
        let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = first.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = first.accept().await.unwrap();
            let _ = s.read(&mut [0u8; 2048]).await;
            let answer = format!(
                "HTTP/1.1 302 Found\r\nLocation: https://cdn.example:{port}/a.jpg\r\nContent-Length: 0\r\n\r\n"
            );
            let _ = s.write_all(answer.as_bytes()).await;
        });
        let e = client
            .get(format!("http://{at}/"))
            .send()
            .await
            .unwrap_err();
        assert!(stopped(&e), "{e:?}");

        let reached = tokio::time::timeout(std::time::Duration::from_millis(300), inside.accept());
        assert!(reached.await.is_err(), "something connected");
    }

    #[tokio::test]
    async fn a_small_file_is_held_to_the_same_rule_when_asked() {
        let mut request = crate::DownloadRequest::new(
            Url::parse("http://127.0.0.1:9/thumb.jpg").unwrap(),
            std::env::temp_dir(),
        );
        request.proxy = Some(crate::request::ProxyConfig::None);
        request.public_only = true;
        let e = crate::fetch_small_file(&crate::EngineConfig::default(), &request, 100)
            .await
            .unwrap_err();
        assert_eq!(e, EngineError::NotPublic);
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
