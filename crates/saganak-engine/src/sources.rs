use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::request::RequestOptions;
use saganak_net::headers;
use saganak_net::{DownloadError, HttpClient, Prober, RangeRequest};

/// Bytes compared to tell two addresses serve the same file.
pub const SAMPLE_LEN: u64 = 64 * 1024;
const SAMPLE_RETRIES: u32 = 3;
const SAMPLE_RETRY: Duration = Duration::from_millis(500);

/// The most connections a server allowed before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnownLimit {
    pub most: u16,
    /// Learned long ago: the server may allow more by now.
    pub old: bool,
}

/// An address the file can come from: the link itself, a mirror, or a refreshed link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub options: RequestOptions,
    /// This address's own `If-Range` value: mirrors have their own `ETag`.
    pub validator: Option<String>,
    /// The most connections its server is known to allow.
    pub max_connections: Option<KnownLimit>,
    /// Where the address leads after redirects: the server whose limits count.
    pub served_from: Option<String>,
    /// It serves only slices of bounded size.
    pub bounded: bool,
}

impl Source {
    pub fn served(&self) -> &str {
        self.served_from.as_deref().unwrap_or(&self.url)
    }

    /// The name of the server that answers in the end.
    pub fn server(&self) -> String {
        host_name(self.served())
    }

    /// The server with its port, as addresses on one server share its limits.
    pub fn origin(&self) -> String {
        url::Url::parse(self.served()).map_or_else(
            |_| self.served().to_owned(),
            |u| {
                format!(
                    "{}:{}",
                    u.host_str().unwrap_or_default().to_ascii_lowercase(),
                    u.port_or_known_default().unwrap_or(0)
                )
            },
        )
    }

    pub fn host(&self) -> String {
        host_name(&self.url)
    }
}

fn host_name(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default()
}

/// A new address for the same file, found when the old one expired (a fresh signed link, say).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefreshedLink {
    pub url: String,
    /// Replaces the request options when given (new cookies, for example).
    pub options: Option<RequestOptions>,
}

/// Finds a fresh address for the file; `None` when it can't.
pub type LinkRefresher = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Option<RefreshedLink>> + Send>> + Send + Sync>;

/// Bytes known to be in the file at `start`, to compare other addresses with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub start: u64,
    pub bytes: Vec<u8>,
}

/// Reads `len` bytes at `start` from an address. A server that is busy for a moment, such as one that hasn't noticed
/// an earlier connection close yet, is asked again.
pub async fn fetch_sample(
    client: &HttpClient,
    url: &str,
    options: &RequestOptions,
    start: u64,
    len: u64,
) -> Result<Sample, DownloadError> {
    for _ in 0..SAMPLE_RETRIES {
        match read_sample(client, url, options, start, len).await {
            Err(e) if e.is_retryable() || matches!(e.http_code(), 403 | 423) => {
                tokio::time::sleep(SAMPLE_RETRY).await;
            }
            other => return other,
        }
    }
    read_sample(client, url, options, start, len).await
}

async fn read_sample(
    client: &HttpClient,
    url: &str,
    options: &RequestOptions,
    start: u64,
    len: u64,
) -> Result<Sample, DownloadError> {
    let range = RangeRequest::closed(start, start + len - 1);
    let mut response = client.send(client.get(url, options, Some(&range))).await?;
    if response.status().as_u16() != 206 {
        return Err(if response.status().as_u16() >= 400 {
            headers::error_from_response(response).await
        } else {
            DownloadError::ResumeUnsupported("no ranges".into())
        });
    }
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    while let Some(chunk) = response.chunk().await? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 >= len {
            break;
        }
    }
    bytes.truncate(usize::try_from(len).unwrap_or(usize::MAX));
    Ok(Sample { start, bytes })
}

/// The request options another address may see. Cookies, passwords, own headers and the referrer were given for the
/// link's server, so only addresses on that very server get them.
pub fn options_for(link: &str, options: &RequestOptions, address: &str) -> RequestOptions {
    let same = match (url::Url::parse(link), url::Url::parse(address)) {
        (Ok(a), Ok(b)) => a.origin().is_tuple() && a.origin() == b.origin(),
        _ => false,
    };
    if same {
        return options.clone();
    }
    RequestOptions {
        user_agent: options.user_agent.clone(),
        ..RequestOptions::default()
    }
}

/// Checks that `candidate` serves the same file as `link`: the same size, ranges, and the same bytes where the
/// samples were taken. Returns the address ready to use, or why it was turned down. The address is kept as given, not
/// where it redirects to: such targets are often signed for a short time.
pub async fn check_same_file(
    client: &HttpClient,
    link: &str,
    candidate: &str,
    options: &RequestOptions,
    total: u64,
    samples: &[Sample],
) -> Result<Source, String> {
    let probe = Prober::new(client.clone())
        .probe(candidate, &options_for(link, options, candidate))
        .await
        .map_err(|e| e.to_string())?;
    if !probe.supports_segmentation() {
        return Err("it doesn't serve ranges".into());
    }
    if probe.content_length != Some(total) {
        return Err(format!(
            "its size differs ({} bytes)",
            probe.content_length.unwrap_or(0)
        ));
    }
    let mut options = options_for(link, options, candidate);
    if probe.dropped_referer {
        options.referer = None;
    }
    if probe.added_referer.is_some() {
        options.referer = probe.added_referer;
    }
    if probe.user_agent.is_some() {
        options.user_agent = probe.user_agent;
    }
    options.browser_tls |= probe.browser_tls;
    for sample in samples {
        let len = sample.bytes.len() as u64;
        let theirs = fetch_sample(client, candidate, &options, sample.start, len)
            .await
            .map_err(|e| e.to_string())?;
        if theirs.bytes != sample.bytes {
            return Err("its bytes differ".into());
        }
    }
    let validator = probe
        .etag
        .filter(|e| headers::is_strong_etag(e))
        .or(probe.last_modified);
    Ok(Source {
        url: candidate.to_owned(),
        options,
        validator,
        max_connections: None,
        served_from: Some(probe.final_url),
        bounded: probe.bounded_ranges,
    })
}
