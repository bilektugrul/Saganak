use crate::client::Response;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_ENCODING, CONTENT_TYPE, ETAG, LAST_MODIFIED};
use saganak_domain::agents::NEUTRAL_USER_AGENT;
use saganak_domain::download::ResumeSupport;
use saganak_domain::files;
use saganak_domain::request::RequestOptions;

use crate::client::{HttpClient, RangeRequest};
use crate::error::{DownloadError, NetCause};
use crate::headers::{self, content_range, text};

/// What a link turned out to be.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct ProbeResult {
    pub request_url: String,
    /// The address after redirects.
    pub final_url: String,
    pub http_code: u16,
    pub content_length: Option<u64>,
    pub resume_support: ResumeSupport,
    pub file_name: String,
    pub mime_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_encoding: Option<String>,
    /// The body comes compressed and the download undoes it, so its real size isn't known up front.
    pub decoded: bool,
    /// The server refused the given identity but took this one; the download must use it too.
    pub user_agent: Option<String>,
    /// The server sends a page instead of the file when asked for all of it, but serves bounded ranges (Google Drive
    /// past its quota); the file is downloaded in slices.
    pub bounded_ranges: bool,
    /// The server refused the request with its referrer but served it without; the download must not send it.
    pub dropped_referer: bool,
    /// The server refused the request without a referrer but served it with its own site as one; the download must send it.
    pub added_referer: Option<String>,
    /// The server turned the plain client away but served a browser's handshake; the download must use it too.
    pub browser_tls: bool,
}

impl ProbeResult {
    /// Several connections need the size and ranges, on an uncompressed body.
    pub fn supports_segmentation(&self) -> bool {
        self.resume_support == ResumeSupport::Supported
            && self.content_length.is_some()
            && self.content_encoding.is_none()
    }
}

/// Looks at a link before downloading. It sends a GET for `bytes=0-` and closes it without reading the body; a HEAD
/// isn't used because many CDNs and signed links answer it differently. A plain 200 isn't trusted to mean "no
/// ranges": `Accept-Ranges` lies on some servers, so `bytes=1-1` is tried.
#[derive(Clone)]
pub struct Prober {
    client: HttpClient,
}

impl Prober {
    pub const fn new(client: HttpClient) -> Self {
        Self { client }
    }

    pub async fn probe(&self, url: &str, options: &RequestOptions) -> Result<ProbeResult, DownloadError> {
        match self.probe_plain(url, options).await {
            Err(error) if HttpClient::can_act_as_browser() && !options.browser_tls && turns_clients_away(&error) => {
                let browser = RequestOptions {
                    browser_tls: true,
                    ..options.clone()
                };
                let mut result = self.probe_plain(url, &browser).await.map_err(|_| error)?;
                result.browser_tls = true;
                Ok(result)
            }
            other => other,
        }
    }

    async fn probe_plain(&self, url: &str, options: &RequestOptions) -> Result<ProbeResult, DownloadError> {
        match self.probe_once(url, options).await {
            Err(error @ DownloadError::Http { code: 401 | 403, .. }) if options.referer.is_some() => {
                let without = RequestOptions {
                    referer: None,
                    ..options.clone()
                };
                let mut result = self.probe_once(url, &without).await.map_err(|_| error)?;
                result.dropped_referer = true;
                Ok(result)
            }
            Err(
                error @ DownloadError::Http {
                    code: 401 | 403 | 404, ..
                },
            ) if options.referer.is_none() => {
                let Some(origin) = site_of(url) else {
                    return Err(error);
                };
                let with = RequestOptions {
                    referer: Some(origin.clone()),
                    ..options.clone()
                };
                let mut result = self.probe_once(url, &with).await.map_err(|_| error)?;
                result.added_referer = Some(origin);
                Ok(result)
            }
            Err(error) if self.dropped_browser_agent(&error, options) => {
                let neutral = RequestOptions {
                    user_agent: Some(NEUTRAL_USER_AGENT.to_owned()),
                    ..options.clone()
                };
                let mut result = self.probe_once(url, &neutral).await.map_err(|_| error)?;
                result.user_agent = Some(NEUTRAL_USER_AGENT.to_owned());
                Ok(result)
            }
            other => other,
        }
    }

    /// Some servers (Hetzner, for one) close connections that carry a browser identity without a browser's TLS
    /// handshake, without a reply. A failure to connect or a timeout isn't that.
    fn dropped_browser_agent(&self, error: &DownloadError, options: &RequestOptions) -> bool {
        let agent = options
            .user_agent
            .as_deref()
            .filter(|a| !a.trim().is_empty())
            .unwrap_or(self.client.default_user_agent());
        matches!(
            error,
            DownloadError::Network {
                cause: NetCause::Closed | NetCause::Other,
                http_code: 0,
                ..
            }
        ) && agent.starts_with("Mozilla/")
    }

    async fn probe_once(&self, url: &str, options: &RequestOptions) -> Result<ProbeResult, DownloadError> {
        let mut result = self.probe_reply(url, options).await?;
        if result.decoded {
            result.content_length = None;
            result.resume_support = ResumeSupport::NotSupported;
        }
        Ok(result)
    }

    async fn probe_reply(&self, url: &str, options: &RequestOptions) -> Result<ProbeResult, DownloadError> {
        let response = self.fetch(url, options, Some(&RangeRequest::open(0))).await?;
        let code = response.status().as_u16();
        if code == 416 {
            return self.probe_without_range(url, options).await;
        }
        let response = check(response).await?;
        let mut result = describe(url, &response);
        if code == 206 {
            let range = content_range(response.headers());
            result.content_length = range.and_then(|r| r.total);
            result.resume_support = if range.is_some() {
                ResumeSupport::Supported
            } else {
                ResumeSupport::Unknown
            };
            return Ok(result);
        }
        let html = headers::is_html(response.headers());
        let length = response.content_length();
        drop(response);
        if html && let Some(bounded) = self.bounded(&result.final_url, options).await {
            return Ok(ProbeResult {
                request_url: url.to_owned(),
                ..bounded
            });
        }
        result.content_length = length;
        result.resume_support = if length.is_some_and(|l| l > 1) && self.verify_range(&result.final_url, options).await
        {
            ResumeSupport::Supported
        } else {
            ResumeSupport::NotSupported
        };
        Ok(result)
    }

    async fn probe_without_range(&self, url: &str, options: &RequestOptions) -> Result<ProbeResult, DownloadError> {
        let response = check(self.fetch(url, options, None).await?).await?;
        let mut result = describe(url, &response);
        result.content_length = response.content_length();
        result.resume_support = ResumeSupport::NotSupported;
        Ok(result)
    }

    /// If a server that sends a page when asked for everything serves a bounded range of a real file, that file.
    async fn bounded(&self, url: &str, options: &RequestOptions) -> Option<ProbeResult> {
        let response = self
            .fetch(url, options, Some(&RangeRequest::closed(0, 1023)))
            .await
            .ok()?;
        let total = content_range(response.headers())
            .and_then(|r| r.total)
            .filter(|t| *t > 0)?;
        if response.status().as_u16() != 206 || headers::is_html(response.headers()) {
            return None;
        }
        let mut result = describe(url, &response);
        result.http_code = 206;
        result.content_length = Some(total);
        result.resume_support = ResumeSupport::Supported;
        result.content_encoding = None;
        result.bounded_ranges = true;
        Some(result)
    }

    async fn verify_range(&self, url: &str, options: &RequestOptions) -> bool {
        match self.fetch(url, options, Some(&RangeRequest::closed(1, 1))).await {
            Ok(r) => r.status().as_u16() == 206 && content_range(r.headers()).is_some(),
            Err(_) => false,
        }
    }

    async fn fetch(
        &self,
        url: &str,
        options: &RequestOptions,
        range: Option<&RangeRequest>,
    ) -> Result<Response, DownloadError> {
        self.client.send(self.client.get(url, options, range)).await
    }
}

/// The reply, or its error.
async fn check(response: Response) -> Result<Response, DownloadError> {
    if response.status().as_u16() >= 400 {
        return Err(headers::error_from_response(response).await);
    }
    Ok(response)
}

fn describe(request_url: &str, response: &Response) -> ProbeResult {
    let h = response.headers();
    let final_url = response.url().to_owned();
    let mime = text(h, CONTENT_TYPE);
    let disposition = h.get(CONTENT_DISPOSITION).map(reqwest::header::HeaderValue::as_bytes);
    let file_name = files::resolve(disposition, &final_url, mime.as_deref());
    // A reply the download will decode is longer than its Content-Length and can't be continued by range.
    let decoded = response.encoding().is_some_and(|e| !e.is_file_format(&file_name));
    ProbeResult {
        request_url: request_url.to_owned(),
        file_name,
        decoded,
        final_url,
        http_code: response.status().as_u16(),
        content_length: None,
        resume_support: ResumeSupport::Unknown,
        mime_type: mime,
        etag: text(h, ETAG),
        last_modified: text(h, LAST_MODIFIED),
        content_encoding: text(h, CONTENT_ENCODING).filter(|e| !e.eq_ignore_ascii_case("identity")),
        user_agent: None,
        bounded_ranges: false,
        dropped_referer: false,
        added_referer: None,
        browser_tls: false,
    }
}

/// A bot check, a refusal or a connection closed without a reply: what servers do to clients that don't look like a
/// browser.
const fn turns_clients_away(error: &DownloadError) -> bool {
    matches!(
        error,
        DownloadError::Challenge { .. }
            | DownloadError::Http { code: 403 | 429, .. }
            | DownloadError::Network {
                cause: NetCause::Closed | NetCause::Other,
                http_code: 0,
                ..
            }
    )
}

/// `https://host/` of a link.
fn site_of(url: &str) -> Option<String> {
    let origin = url::Url::parse(url).ok()?.origin();
    origin.is_tuple().then(|| format!("{}/", origin.ascii_serialization()))
}
