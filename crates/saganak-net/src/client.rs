use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bytes::Bytes;
use reqwest::StatusCode;
use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, AUTHORIZATION, COOKIE, HeaderMap, HeaderName, HeaderValue, IF_RANGE, RANGE, REFERER,
    USER_AGENT,
};
use saganak_domain::agents::ANDROID_USER_AGENT;
use saganak_domain::request::RequestOptions;

use crate::dns::{DnsConfig, FallbackResolver};
use crate::error::{DownloadError, NetCause};
use crate::source::{ByteStream, Reply, ReplySource};

/// How long an HTTP/2 connection with open requests may be silent before it's checked, and how long the server may
/// take to answer. All requests share it, so when it dies none of them could tell the others.
const HTTP2_CHECK: Duration = Duration::from_secs(10);

/// Whether an address may be connected to.
pub type AddressFilter = Arc<dyn Fn(IpAddr) -> bool + Send + Sync>;

/// The proxy for an address, or `None` to connect directly.
pub type ProxyLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[derive(Clone, Default)]
pub enum ProxyChoice {
    /// What the environment says (`HTTPS_PROXY` and the like).
    #[default]
    System,
    Direct,
    Fixed(String),
    /// Asked per address, as a PAC script or the operating system decides.
    Lookup(ProxyLookup),
}

impl std::fmt::Debug for ProxyChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::System => f.write_str("System"),
            Self::Direct => f.write_str("Direct"),
            Self::Fixed(url) => write!(f, "Fixed({url})"),
            Self::Lookup(_) => f.write_str("Lookup"),
        }
    }
}

#[derive(Clone)]
pub struct ClientConfig {
    /// With HTTP/2 a download's connections share one TCP connection; some servers and networks only work over it.
    pub http2: bool,
    pub connect_timeout: Duration,
    /// No bytes for this long counts as a dropped connection.
    pub read_timeout: Duration,
    /// Sent when a request names no identity; none is sent when it is empty.
    pub default_user_agent: String,
    pub proxy: ProxyChoice,
    pub dns: DnsConfig,
    pub local_address: Option<IpAddr>,
    /// The network device connections are held to; Windows can't.
    pub device: Option<String>,
    pub redirects: bool,
    /// Refuse servers whose HTTPS certificate isn't valid.
    pub check_certificates: bool,
    /// Addresses a host name resolves to are dropped at connect time unless this keeps them.
    pub resolve_filter: Option<AddressFilter>,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            http2: true,
            connect_timeout: Duration::from_secs(20),
            read_timeout: Duration::from_secs(30),
            default_user_agent: ANDROID_USER_AGENT.to_owned(),
            proxy: ProxyChoice::System,
            dns: DnsConfig::default(),
            local_address: None,
            device: None,
            redirects: true,
            check_certificates: true,
            resolve_filter: None,
        }
    }
}

/// The byte range a request asks for: `bytes=first-` or `bytes=first-last`, with `If-Range` when the file can be
/// told by a validator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangeRequest {
    pub first: u64,
    pub last: Option<u64>,
    pub if_range: Option<String>,
}

impl RangeRequest {
    pub const fn open(first: u64) -> Self {
        Self {
            first,
            last: None,
            if_range: None,
        }
    }

    pub const fn closed(first: u64, last: u64) -> Self {
        Self {
            first,
            last: Some(last),
            if_range: None,
        }
    }

    fn header(&self) -> String {
        match self.last {
            Some(last) => format!("bytes={}-{last}", self.first),
            None => format!("bytes={}-", self.first),
        }
    }
}

/// A cheap handle to one connection pool; clone it freely.
#[derive(Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    default_user_agent: Arc<str>,
    config: Arc<ClientConfig>,
    /// Answers every request in place of the network.
    source: Option<Arc<dyn ReplySource>>,
    #[cfg_attr(not(feature = "browser-tls"), allow(dead_code))]
    resolver: FallbackResolver,
    #[cfg(feature = "browser-tls")]
    browser: Arc<OnceLock<Result<wreq::Client, String>>>,
}

/// A request ready to send: plain, or with a browser's TLS and HTTP/2 handshake.
pub struct Request(RequestKind);

enum RequestKind {
    Plain(reqwest::RequestBuilder),
    Ftp(crate::ftp::FtpRequest),
    Own {
        source: Arc<dyn ReplySource>,
        url: String,
        range: Option<RangeRequest>,
    },
    #[cfg(feature = "browser-tls")]
    Browser(wreq::RequestBuilder),
    Failed(DownloadError),
}

impl HttpClient {
    /// The resolver the client looks hosts up with.
    pub fn resolver(&self) -> FallbackResolver {
        self.resolver.clone()
    }

    pub fn config(&self) -> &ClientConfig {
        &self.config
    }

    pub fn new(config: &ClientConfig) -> Result<Self, DownloadError> {
        let resolver = FallbackResolver::with_config(config.dns.clone());
        let mut builder = reqwest::Client::builder()
            .connect_timeout(config.connect_timeout)
            .read_timeout(config.read_timeout)
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(64)
            .tcp_nodelay(true)
            .local_address(config.local_address);
        builder = match &config.resolve_filter {
            Some(keep) => builder.dns_resolver(Arc::new(crate::dns::FilteredResolver::new(
                resolver.clone(),
                Arc::clone(keep),
            ))),
            None => builder.dns_resolver(Arc::new(resolver.clone())),
        };
        if let Some(device) = &config.device {
            #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
            {
                builder = builder.interface(device);
            }
            #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
            return Err(DownloadError::Unknown(format!("Can't connect through {device} only")));
        }
        if !config.redirects {
            builder = builder.redirect(reqwest::redirect::Policy::none());
        }
        if !config.check_certificates {
            builder = builder.danger_accept_invalid_certs(true);
        }
        builder = if config.http2 {
            builder
                .http2_keep_alive_interval(HTTP2_CHECK)
                .http2_keep_alive_timeout(HTTP2_CHECK)
        } else {
            builder.http1_only()
        };
        builder = match &config.proxy {
            ProxyChoice::System => builder,
            ProxyChoice::Direct => builder.no_proxy(),
            ProxyChoice::Fixed(url) => builder.proxy(
                reqwest::Proxy::all(url.as_str()).map_err(|e| DownloadError::Unknown(format!("Proxy {url}: {e}")))?,
            ),
            ProxyChoice::Lookup(lookup) => {
                let lookup = lookup.clone();
                builder.proxy(reqwest::Proxy::custom(move |url| lookup(url.as_str())))
            }
        };
        let inner = builder
            .build()
            .map_err(|e| DownloadError::Unknown(format!("HTTP client: {e}")))?;
        Ok(Self {
            inner,
            default_user_agent: config.default_user_agent.as_str().into(),
            config: Arc::new(config.clone()),
            source: None,
            resolver,
            #[cfg(feature = "browser-tls")]
            browser: Arc::new(OnceLock::new()),
        })
    }

    /// The same client with connections of its own; with HTTP/2 a new request would otherwise share the connection of
    /// the ones before it.
    pub fn with_new_connections(&self) -> Result<Self, DownloadError> {
        Ok(Self {
            source: self.source.clone(),
            ..Self::new(&self.config)?
        })
    }

    /// The same client with every request answered by `source`; nothing goes over the network.
    #[must_use]
    pub fn with_source(&self, source: Arc<dyn ReplySource>) -> Self {
        Self {
            source: Some(source),
            ..self.clone()
        }
    }

    /// Whether requests can connect the way a browser does.
    pub const fn can_act_as_browser() -> bool {
        cfg!(feature = "browser-tls")
    }

    /// A GET that takes a compressed reply, for text read whole (playlists, pages); undo it with
    /// [`Response::decode_body`].
    pub fn get_compressed(&self, url: &str, options: &RequestOptions) -> Request {
        let mut request = self.get(url, options, None);
        let value = HeaderValue::from_static(crate::decode::Encoding::ACCEPTED);
        request.0 = match request.0 {
            RequestKind::Plain(b) => RequestKind::Plain(b.header(ACCEPT_ENCODING, value)),
            #[cfg(feature = "browser-tls")]
            RequestKind::Browser(b) => RequestKind::Browser(b.header(ACCEPT_ENCODING, value)),
            other @ (RequestKind::Failed(_) | RequestKind::Ftp(_) | RequestKind::Own { .. }) => other,
        };
        request
    }

    /// A GET with the download's identity, referrer, cookies, credentials and headers. Compression is turned off so
    /// sizes and byte positions match the file.
    pub fn get(&self, url: &str, options: &RequestOptions, range: Option<&RangeRequest>) -> Request {
        if let Some(source) = &self.source {
            return Request(RequestKind::Own {
                source: Arc::clone(source),
                url: url.to_owned(),
                range: range.cloned(),
            });
        }
        let agent = options
            .user_agent
            .as_deref()
            .filter(|a| !a.trim().is_empty())
            .unwrap_or(&self.default_user_agent);
        if url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("ftp://")) {
            return Request(RequestKind::Ftp(crate::ftp::FtpRequest {
                url: url.to_owned(),
                first: range.map_or(0, |r| r.first),
                last: range.and_then(|r| r.last),
                ranged: range.is_some(),
                auth: options.basic_auth.clone(),
            }));
        }
        let headers = request_headers(agent, options, range);
        let auth = options.basic_auth.as_deref().and_then(|a| a.split_once(':'));
        #[cfg(feature = "browser-tls")]
        if options.browser_tls {
            return Request(match self.browser_client() {
                Ok(client) => {
                    let mut builder = client.get(url).emulation(emulation_for(agent)).headers(headers);
                    if let ProxyChoice::Lookup(lookup) = &self.config.proxy
                        && let Some(proxy) = lookup(url).and_then(|p| wreq::Proxy::all(p.as_str()).ok())
                    {
                        builder = builder.proxy(proxy);
                    }
                    if let Some((user, password)) = auth {
                        builder = builder.basic_auth(user, Some(password));
                    }
                    RequestKind::Browser(builder)
                }
                Err(e) => RequestKind::Failed(e),
            });
        }
        let mut builder = self.inner.get(url).headers(headers);
        if let Some((user, password)) = auth {
            builder = builder.basic_auth(user, Some(password));
        }
        Request(RequestKind::Plain(builder))
    }

    pub fn default_user_agent(&self) -> &str {
        &self.default_user_agent
    }

    pub async fn send(&self, request: Request) -> Result<Response, DownloadError> {
        match request.0 {
            RequestKind::Plain(builder) => {
                let response = builder.send().await?;
                Ok(Response {
                    status: response.status(),
                    url: response.url().to_string(),
                    body: Body::Plain(response),
                    decoder: None,
                    ended: false,
                })
            }
            #[cfg(feature = "browser-tls")]
            RequestKind::Browser(builder) => {
                let response = builder.send().await?;
                let status = StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::OK);
                let url = response.uri().to_string();
                let headers = response.headers().clone();
                let length = response.content_length();
                Ok(Response {
                    status,
                    url,
                    body: Body::Stream {
                        headers,
                        length,
                        stream: Box::pin(futures_util::StreamExt::map(response.bytes_stream(), |r| {
                            r.map_err(DownloadError::from)
                        })),
                    },
                    decoder: None,
                    ended: false,
                })
            }
            RequestKind::Ftp(request) => {
                let url = request.url.clone();
                let reply =
                    crate::ftp::fetch(request, self.config.connect_timeout.max(Duration::from_secs(20))).await?;
                Ok(Response::of(url, reply))
            }
            RequestKind::Own { source, url, range } => Ok(Response::of(url, source.get(range).await?)),
            RequestKind::Failed(e) => Err(e),
        }
    }

    #[cfg(feature = "browser-tls")]
    fn browser_client(&self) -> Result<wreq::Client, DownloadError> {
        let built = self.browser.get_or_init(|| {
            let mut builder = wreq::Client::builder()
                .connect_timeout(self.config.connect_timeout)
                .read_timeout(self.config.read_timeout)
                .pool_idle_timeout(Duration::from_secs(90))
                .pool_max_idle_per_host(64)
                .tcp_nodelay(true)
                .local_address(self.config.local_address)
                .dns_resolver(self.resolver.clone());
            builder = match &self.config.proxy {
                ProxyChoice::System => builder,
                ProxyChoice::Direct | ProxyChoice::Lookup(_) => builder.no_proxy(),
                ProxyChoice::Fixed(url) => match wreq::Proxy::all(url.as_str()) {
                    Ok(proxy) => builder.proxy(proxy),
                    Err(e) => return Err(format!("proxy {url}: {e}")),
                },
            };
            builder.build().map_err(|e| e.to_string())
        });
        built
            .clone()
            .map_err(|e| DownloadError::Unknown(format!("Browser HTTP client: {e}")))
    }
}

fn request_headers(agent: &str, options: &RequestOptions, range: Option<&RangeRequest>) -> HeaderMap {
    let mut map = HeaderMap::new();
    let mut put = |name: HeaderName, value: &str| {
        if let Ok(value) = HeaderValue::from_str(value) {
            map.insert(name, value);
        }
    };
    if !agent.is_empty() {
        put(USER_AGENT, agent);
    }
    put(ACCEPT_ENCODING, "identity");
    put(ACCEPT, "*/*");
    if let Some(referer) = options.referer.as_deref().filter(|r| !r.trim().is_empty()) {
        put(REFERER, referer);
    }
    if let Some(cookies) = options.cookies.as_deref().filter(|c| !c.trim().is_empty()) {
        put(COOKIE, cookies);
    }
    for (name, value) in &options.headers {
        let Ok(name) = HeaderName::from_bytes(name.trim().as_bytes()) else {
            continue;
        };
        if name != AUTHORIZATION || options.basic_auth.is_none() {
            put(name, value.trim());
        }
    }
    if let Some(range) = range {
        put(RANGE, &range.header());
        if let Some(validator) = &range.if_range {
            put(IF_RANGE, validator);
        }
    }
    map
}

#[cfg(feature = "browser-tls")]
fn emulation_for(agent: &str) -> wreq_util::Profile {
    use wreq_util::Emulation;
    if agent.contains("Firefox/") {
        Emulation::Firefox151
    } else if agent.contains("Edg/") {
        Emulation::Edge148
    } else {
        Emulation::Chrome149
    }
}

/// A response's head and its body, read chunk by chunk.
pub struct Response {
    status: StatusCode,
    url: String,
    body: Body,
    decoder: Option<crate::decode::Decoder>,
    ended: bool,
}

enum Body {
    Plain(reqwest::Response),
    Stream {
        headers: HeaderMap,
        length: Option<u64>,
        stream: ByteStream,
    },
}

impl Response {
    fn of(url: String, reply: Reply) -> Self {
        Self {
            status: reply.status,
            url,
            body: Body::Stream {
                headers: reply.headers,
                length: reply.length,
                stream: reply.body,
            },
            decoder: None,
            ended: false,
        }
    }

    pub const fn status(&self) -> StatusCode {
        self.status
    }

    /// Where the request ended up after redirects.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn headers(&self) -> &HeaderMap {
        match &self.body {
            Body::Plain(r) => r.headers(),
            Body::Stream { headers, .. } => headers,
        }
    }

    pub fn content_length(&self) -> Option<u64> {
        match &self.body {
            Body::Plain(r) => r.content_length(),
            Body::Stream { length, .. } => *length,
        }
    }

    /// The whole body.
    pub async fn bytes(mut self) -> Result<Vec<u8>, DownloadError> {
        let mut all = Vec::new();
        while let Some(chunk) = self.chunk().await? {
            all.extend_from_slice(&chunk);
        }
        Ok(all)
    }

    /// The body's `Content-Encoding`, when it's one this can undo.
    pub fn encoding(&self) -> Option<crate::decode::Encoding> {
        self.headers()
            .get(reqwest::header::CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .and_then(crate::decode::Encoding::from_header)
    }

    /// Undoes the body's `Content-Encoding` from here on, so [`Self::chunk`] gives the real bytes. Returns whether it
    /// will.
    pub fn decode_body(&mut self) -> bool {
        if self.decoder.is_none()
            && let Some(encoding) = self.encoding()
        {
            self.decoder = crate::decode::Decoder::new(encoding).ok();
        }
        self.decoder.is_some()
    }

    /// The next piece of the body; `None` at its end.
    pub async fn chunk(&mut self) -> Result<Option<Bytes>, DownloadError> {
        if self.decoder.is_none() {
            return self.raw_chunk().await;
        }
        loop {
            if self.ended {
                return Ok(None);
            }
            let Some(raw) = self.raw_chunk().await? else {
                self.ended = true;
                let rest = self
                    .decoder
                    .take()
                    .map(crate::decode::Decoder::finish)
                    .transpose()
                    .map_err(|e| DownloadError::network(format!("Could not decode the reply: {e}"), NetCause::Closed))?
                    .unwrap_or_default();
                return Ok((!rest.is_empty()).then(|| Bytes::from(rest)));
            };
            let decoder = self
                .decoder
                .as_mut()
                .ok_or_else(|| DownloadError::Unknown("decoder".into()))?;
            let out = decoder
                .push(&raw)
                .map_err(|e| DownloadError::network(format!("Could not decode the reply: {e}"), NetCause::Closed))?;
            if !out.is_empty() {
                return Ok(Some(Bytes::from(out)));
            }
        }
    }

    async fn raw_chunk(&mut self) -> Result<Option<Bytes>, DownloadError> {
        if self.ended {
            return Ok(None);
        }
        match &mut self.body {
            Body::Plain(r) => Ok(r.chunk().await?),
            Body::Stream { stream, .. } => {
                use futures_util::StreamExt;
                stream.next().await.transpose()
            }
        }
    }
}
