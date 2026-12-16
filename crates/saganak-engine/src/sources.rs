use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use saganak_domain::request::RequestOptions;
use saganak_net::headers;
use saganak_net::{DownloadError, HttpClient, Prober, RangeRequest};

/// Bytes compared to tell two addresses serve the same file.
pub const SAMPLE_LEN: u64 = 64 * 1024;

/// An address the file can come from: the link itself, a mirror, or a refreshed link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub options: RequestOptions,
    /// This address's own `If-Range` value: mirrors have their own `ETag`.
    pub validator: Option<String>,
}

impl Source {
    pub fn host(&self) -> String {
        url::Url::parse(&self.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default()
    }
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

/// Reads `len` bytes at `start` from an address.
pub async fn fetch_sample(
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

/// Checks that `candidate` serves the same file: the same size, ranges, and the same bytes where `sample` was taken.
/// Returns the address ready to use, or why it was turned down.
pub async fn check_same_file(
    client: &HttpClient,
    candidate: &str,
    options: &RequestOptions,
    total: u64,
    sample: &Sample,
) -> Result<Source, String> {
    let probe = Prober::new(client.clone())
        .probe(candidate, options)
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
    let len = sample.bytes.len() as u64;
    let theirs = fetch_sample(client, &probe.final_url, options, sample.start, len)
        .await
        .map_err(|e| e.to_string())?;
    if theirs.bytes != sample.bytes {
        return Err("its bytes differ".into());
    }
    let validator = probe
        .etag
        .filter(|e| headers::is_strong_etag(e))
        .or(probe.last_modified);
    Ok(Source {
        url: probe.final_url,
        options: options.clone(),
        validator,
    })
}
