use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, AUTHORIZATION, COOKIE, HeaderName, HeaderValue, IF_RANGE, RANGE, REFERER, USER_AGENT,
};
use reqwest::{RequestBuilder, Response};
use saganak_domain::agents::ANDROID_USER_AGENT;
use saganak_domain::request::RequestOptions;

use crate::dns::FallbackResolver;
use crate::error::DownloadError;

#[derive(Clone, Debug)]
pub struct ClientConfig {
    /// With HTTP/2 a download's connections share one TCP connection; some servers and networks only work over it.
    pub http2: bool,
    pub connect_timeout: Duration,
    /// No bytes for this long counts as a dropped connection.
    pub read_timeout: Duration,
    /// Sent when a request names no identity.
    pub default_user_agent: String,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            http2: true,
            connect_timeout: Duration::from_secs(20),
            read_timeout: Duration::from_secs(30),
            default_user_agent: ANDROID_USER_AGENT.to_owned(),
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
}

impl HttpClient {
    pub fn new(config: &ClientConfig) -> Result<Self, DownloadError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(config.connect_timeout)
            .read_timeout(config.read_timeout)
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(64)
            .tcp_nodelay(true)
            .dns_resolver(Arc::new(FallbackResolver::new()));
        if !config.http2 {
            builder = builder.http1_only();
        }
        let inner = builder
            .build()
            .map_err(|e| DownloadError::Unknown(format!("HTTP client: {e}")))?;
        Ok(Self {
            inner,
            default_user_agent: config.default_user_agent.as_str().into(),
        })
    }

    /// A GET with the download's identity, referrer, cookies, credentials and headers. Compression is turned off so
    /// sizes and byte positions match the file.
    pub fn get(&self, url: &str, options: &RequestOptions, range: Option<&RangeRequest>) -> RequestBuilder {
        let agent = options
            .user_agent
            .as_deref()
            .filter(|a| !a.trim().is_empty())
            .unwrap_or(&self.default_user_agent);
        let mut builder = self
            .inner
            .get(url)
            .header(USER_AGENT, agent)
            .header(ACCEPT_ENCODING, "identity")
            .header(ACCEPT, "*/*");
        if let Some(referer) = options.referer.as_deref().filter(|r| !r.trim().is_empty()) {
            builder = builder.header(REFERER, referer);
        }
        if let Some(cookies) = options.cookies.as_deref().filter(|c| !c.trim().is_empty()) {
            builder = builder.header(COOKIE, cookies);
        }
        if let Some((user, password)) = options.basic_auth.as_deref().and_then(|a| a.split_once(':')) {
            builder = builder.basic_auth(user, Some(password));
        }
        for (name, value) in &options.headers {
            let (Ok(name), Ok(value)) = (
                HeaderName::from_bytes(name.trim().as_bytes()),
                HeaderValue::from_str(value.trim()),
            ) else {
                continue;
            };
            if name != AUTHORIZATION || options.basic_auth.is_none() {
                builder = builder.header(name, value);
            }
        }
        if let Some(range) = range {
            builder = builder.header(RANGE, range.header());
            if let Some(validator) = &range.if_range {
                builder = builder.header(IF_RANGE, validator);
            }
        }
        builder
    }

    pub fn default_user_agent(&self) -> &str {
        &self.default_user_agent
    }

    pub async fn send(&self, request: RequestBuilder) -> Result<Response, DownloadError> {
        Ok(request.send().await?)
    }
}
