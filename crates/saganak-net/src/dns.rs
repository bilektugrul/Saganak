use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use saganak_domain::settings::DnsMode;

/// Public resolvers asked by address, so reaching them needs no DNS of its own.
const SERVERS: [&str; 2] = ["https://1.1.1.1/dns-query", "https://8.8.8.8/resolve"];
const MIN_TTL: Duration = Duration::from_secs(60);

/// Asks the system first; when it can't find a host (a provider blocking a site in its DNS, say) asks public
/// DNS-over-HTTPS resolvers, like browsers do.
#[derive(Clone)]
pub struct FallbackResolver {
    inner: Arc<Inner>,
}

struct Inner {
    mode: DnsMode,
    doh: reqwest::Client,
    cache: Mutex<HashMap<String, (Instant, Vec<IpAddr>)>>,
}

impl FallbackResolver {
    pub fn new() -> Self {
        Self::with_mode(DnsMode::Fallback)
    }

    pub fn with_mode(mode: DnsMode) -> Self {
        let doh = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_default();
        Self {
            inner: Arc::new(Inner {
                mode,
                doh,
                cache: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The host's addresses from DNS-over-HTTPS, kept for their time to live.
    pub async fn over_https(&self, host: &str) -> Option<Vec<IpAddr>> {
        if let Some((until, ips)) = self.cached(host)
            && until > Instant::now()
        {
            return Some(ips);
        }
        for server in SERVERS {
            let mut found = Vec::new();
            let mut ttl = u64::MAX;
            for kind in ["A", "AAAA"] {
                let Some((ips, t)) = self.ask(server, host, kind).await else {
                    continue;
                };
                found.extend(ips);
                ttl = ttl.min(t);
            }
            if !found.is_empty() {
                let keep = Duration::from_secs(ttl).max(MIN_TTL);
                self.inner
                    .cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(host.to_owned(), (Instant::now() + keep, found.clone()));
                return Some(found);
            }
        }
        None
    }

    fn cached(&self, host: &str) -> Option<(Instant, Vec<IpAddr>)> {
        self.inner
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(host)
            .cloned()
    }

    async fn ask(&self, server: &str, host: &str, kind: &str) -> Option<(Vec<IpAddr>, u64)> {
        let body = self
            .inner
            .doh
            .get(format!("{server}?name={host}&type={kind}"))
            .header("Accept", "application/dns-json")
            .send()
            .await
            .ok()?
            .bytes()
            .await
            .ok()?;
        let reply: serde_json::Value = serde_json::from_slice(&body).ok()?;
        let answers = reply.get("Answer")?.as_array()?;
        let mut ttl = u64::MAX;
        let ips: Vec<IpAddr> = answers
            .iter()
            .filter_map(|a| {
                let ip = a.get("data")?.as_str()?.parse::<IpAddr>().ok()?;
                ttl = ttl.min(a.get("TTL").and_then(serde_json::Value::as_u64).unwrap_or(300));
                Some(ip)
            })
            .collect();
        (!ips.is_empty()).then_some((ips, ttl))
    }
}

impl Default for FallbackResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl FallbackResolver {
    async fn addresses(&self, host: String) -> Result<Vec<SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
        let direct = host.parse::<IpAddr>().is_ok() || host == "localhost";
        if self.inner.mode == DnsMode::Doh
            && !direct
            && let Some(ips) = self.over_https(&host).await
        {
            return Ok(ips.into_iter().map(|ip| SocketAddr::new(ip, 0)).collect());
        }
        match tokio::net::lookup_host((host.as_str(), 0)).await {
            Ok(addrs) => {
                let addrs: Vec<SocketAddr> = addrs.collect();
                if addrs.is_empty() {
                    return Err(format!("no address for {host}").into());
                }
                Ok(addrs)
            }
            Err(e) if self.inner.mode == DnsMode::System || direct => Err(e.into()),
            Err(e) => match self.over_https(&host).await {
                Some(ips) => Ok(ips.into_iter().map(|ip| SocketAddr::new(ip, 0)).collect()),
                None => Err(e.into()),
            },
        }
    }
}

#[cfg(feature = "browser-tls")]
impl wreq::dns::Resolve for FallbackResolver {
    fn resolve(&self, name: wreq::dns::Name) -> wreq::dns::Resolving {
        let this = self.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs = this.addresses(host).await?;
            Ok(Box::new(addrs.into_iter()) as wreq::dns::Addrs)
        })
    }
}

impl Resolve for FallbackResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let this = self.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs = this.addresses(host).await?;
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}
