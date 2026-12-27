use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use saganak_domain::dns::Upstream;
use saganak_domain::settings::{DnsMode, DnsProtocol, Settings};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::client::AddressFilter;
use crate::dns_wire::{self, Reply, TYPE_A, TYPE_AAAA};

const MIN_TTL: Duration = Duration::from_secs(60);
const ASK_TIMEOUT: Duration = Duration::from_secs(5);

/// How host names are looked up: the mode, the resolver asked besides the system's, and whether the system is
/// asked when that resolver can't be reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsConfig {
    pub mode: DnsMode,
    pub upstream: Option<Upstream>,
    pub fallback: bool,
}

impl DnsConfig {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            mode: settings.dns_mode,
            upstream: Upstream::from_settings(settings),
            fallback: settings.dns_fallback,
        }
    }
}

impl Default for DnsConfig {
    fn default() -> Self {
        Self::from_settings(&Settings::default())
    }
}

/// Asks the system first; when it can't find a host (a provider blocking a site in its DNS, say) asks the chosen
/// public resolver, like browsers do. In the other modes the resolver is asked first, or never.
#[derive(Clone)]
pub struct FallbackResolver {
    inner: Arc<Inner>,
}

struct Inner {
    config: DnsConfig,
    doh: reqwest::Client,
    tls: Option<tokio_rustls::TlsConnector>,
    cache: Mutex<HashMap<String, (Instant, Vec<IpAddr>)>>,
}

impl FallbackResolver {
    pub fn new() -> Self {
        Self::with_config(DnsConfig::default())
    }

    pub fn with_config(config: DnsConfig) -> Self {
        let doh = reqwest::Client::builder()
            .connect_timeout(ASK_TIMEOUT)
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_default();
        let roots = tokio_rustls::rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        #[allow(deprecated)]
        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let tls = tokio_rustls::rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map(|b| b.with_root_certificates(roots).with_no_client_auth());
        Self {
            inner: Arc::new(Inner {
                config,
                doh,
                tls: tls.ok().map(|c| tokio_rustls::TlsConnector::from(Arc::new(c))),
                cache: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The host's addresses from the chosen resolver, kept for their time to live.
    pub async fn from_upstream(&self, host: &str) -> Option<Vec<IpAddr>> {
        let upstream = self.inner.config.upstream.as_ref()?;
        if let Some((until, ips)) = self.cached(host)
            && until > Instant::now()
        {
            return Some(ips);
        }
        let mut found = Vec::new();
        let mut ttl = u32::MAX;
        for kind in [TYPE_A, TYPE_AAAA] {
            let Some((ips, t)) = self.ask(upstream, host, kind).await else {
                continue;
            };
            found.extend(ips);
            ttl = ttl.min(t);
        }
        if found.is_empty() {
            return None;
        }
        let keep = Duration::from_secs(u64::from(ttl)).max(MIN_TTL);
        self.inner
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(host.to_owned(), (Instant::now() + keep, found.clone()));
        Some(found)
    }

    fn cached(&self, host: &str) -> Option<(Instant, Vec<IpAddr>)> {
        self.inner
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(host)
            .cloned()
    }

    async fn ask(&self, upstream: &Upstream, host: &str, kind: u16) -> Option<(Vec<IpAddr>, u32)> {
        let id = query_id(host, kind);
        let query = dns_wire::query(id, host, kind)?;
        let reply = match upstream.protocol {
            DnsProtocol::Https => self.over_https(&upstream.doh, &query).await,
            DnsProtocol::Tls => self.over_tls(upstream, &query).await,
            DnsProtocol::Plain => self.over_udp(&upstream.servers, &query, id).await,
        }?;
        match dns_wire::parse(id, &reply)? {
            Reply::Addresses(ips, ttl) => (!ips.is_empty()).then_some((ips, ttl)),
            Reply::Truncated => None,
        }
    }

    async fn over_https(&self, url: &str, query: &[u8]) -> Option<Vec<u8>> {
        let response = self
            .inner
            .doh
            .post(url)
            .header("Content-Type", "application/dns-message")
            .header("Accept", "application/dns-message")
            .body(query.to_vec())
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        response.bytes().await.ok().map(|b| b.to_vec())
    }

    async fn over_tls(&self, upstream: &Upstream, query: &[u8]) -> Option<Vec<u8>> {
        let connector = self.inner.tls.as_ref()?;
        let name = tokio_rustls::rustls::pki_types::ServerName::try_from(upstream.tls_name.clone()).ok()?;
        for server in &upstream.servers {
            let attempt = async {
                let tcp = tokio::net::TcpStream::connect(server).await.ok()?;
                let stream = connector.connect(name.clone(), tcp).await.ok()?;
                exchange_tcp(stream, query).await
            };
            if let Ok(Some(reply)) = tokio::time::timeout(ASK_TIMEOUT, attempt).await {
                return Some(reply);
            }
        }
        None
    }

    async fn over_udp(&self, servers: &[SocketAddr], query: &[u8], id: u16) -> Option<Vec<u8>> {
        for server in servers {
            let attempt = async {
                let local: SocketAddr = if server.is_ipv4() {
                    ([0, 0, 0, 0], 0).into()
                } else {
                    ([0u16; 8], 0).into()
                };
                let socket = tokio::net::UdpSocket::bind(local).await.ok()?;
                socket.send_to(query, server).await.ok()?;
                let mut buf = vec![0u8; 4096];
                loop {
                    let (n, from) = socket.recv_from(&mut buf).await.ok()?;
                    if from == *server && n >= 2 && u16::from_be_bytes([buf[0], buf[1]]) == id {
                        buf.truncate(n);
                        return Some(buf);
                    }
                }
            };
            let Ok(Some(reply)) = tokio::time::timeout(ASK_TIMEOUT, attempt).await else {
                continue;
            };
            if matches!(dns_wire::parse(id, &reply), Some(Reply::Truncated)) {
                let tcp = async { exchange_tcp(tokio::net::TcpStream::connect(server).await.ok()?, query).await };
                if let Ok(Some(full)) = tokio::time::timeout(ASK_TIMEOUT, tcp).await {
                    return Some(full);
                }
                continue;
            }
            return Some(reply);
        }
        None
    }
}

/// A query and its reply over a stream, each with its two-byte length in front.
async fn exchange_tcp<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    mut stream: S,
    query: &[u8],
) -> Option<Vec<u8>> {
    let len = u16::try_from(query.len()).ok()?;
    let mut framed = len.to_be_bytes().to_vec();
    framed.extend_from_slice(query);
    stream.write_all(&framed).await.ok()?;
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await.ok()?;
    let mut reply = vec![0u8; usize::from(u16::from_be_bytes(head))];
    stream.read_exact(&mut reply).await.ok()?;
    Some(reply)
}

/// A query ID that differs per host, kind and moment, so a stray reply isn't taken for this one.
fn query_id(host: &str, kind: u16) -> u16 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let mut h = nanos ^ u32::from(kind).rotate_left(16);
    for b in host.bytes() {
        h = h.rotate_left(5) ^ u32::from(b);
    }
    u16::try_from((h ^ (h >> 16)) & 0xffff).unwrap_or_default()
}

impl Default for FallbackResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl FallbackResolver {
    /// The host's addresses, looked up the way downloads look them up.
    pub async fn lookup(&self, host: &str) -> Result<Vec<IpAddr>, Box<dyn std::error::Error + Send + Sync>> {
        Ok(self
            .addresses(host.to_owned())
            .await?
            .into_iter()
            .map(|a| a.ip())
            .collect())
    }

    async fn addresses(&self, host: String) -> Result<Vec<SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
        let direct = host.parse::<IpAddr>().is_ok() || host == "localhost";
        let config = &self.inner.config;
        let to_addrs = |ips: Vec<IpAddr>| ips.into_iter().map(|ip| SocketAddr::new(ip, 0)).collect::<Vec<_>>();
        if config.mode == DnsMode::Doh && !direct {
            if let Some(ips) = self.from_upstream(&host).await {
                return Ok(to_addrs(ips));
            }
            if !config.fallback {
                return Err(format!("the chosen DNS server didn't find {host}").into());
            }
        }
        match tokio::net::lookup_host((host.as_str(), 0)).await {
            Ok(addrs) => {
                let addrs: Vec<SocketAddr> = addrs.collect();
                if addrs.is_empty() {
                    return Err(format!("no address for {host}").into());
                }
                Ok(addrs)
            }
            Err(e) if config.mode != DnsMode::Fallback || direct => Err(e.into()),
            Err(e) => match self.from_upstream(&host).await {
                Some(ips) => Ok(to_addrs(ips)),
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

/// Resolves through another resolver and keeps only the addresses `keep` accepts, so a check and the connection
/// use the same answer.
#[derive(Clone)]
pub struct FilteredResolver {
    inner: FallbackResolver,
    keep: AddressFilter,
}

impl FilteredResolver {
    pub fn new(inner: FallbackResolver, keep: AddressFilter) -> Self {
        Self { inner, keep }
    }
}

impl Resolve for FilteredResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let this = self.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let kept: Vec<SocketAddr> = this
                .inner
                .addresses(host)
                .await?
                .into_iter()
                .filter(|a| (this.keep)(a.ip()))
                .collect();
            if kept.is_empty() {
                return Err("no allowed address".into());
            }
            Ok(Box::new(kept.into_iter()) as Addrs)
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
