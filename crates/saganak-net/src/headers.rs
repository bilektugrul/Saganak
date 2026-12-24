use std::time::{Duration, SystemTime};

use crate::client::Response;
use reqwest::header::{CONTENT_TYPE, HeaderMap, RETRY_AFTER, SERVER};

use crate::error::{DownloadError, NetCause};

/// The range a 206 reply holds: inclusive bounds and the file's full size when given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentRange {
    pub first: u64,
    pub last: u64,
    pub total: Option<u64>,
}

/// `bytes 0-99/1000`, `bytes 0-99/*`.
pub fn parse_content_range(value: &str) -> Option<ContentRange> {
    let value = value.trim();
    value.get(..6).filter(|unit| unit.eq_ignore_ascii_case("bytes "))?;
    let (range, total) = value[6..].trim().split_once('/')?;
    let (first, last) = range.split_once('-')?;
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some(ContentRange {
        first: first.trim().parse().ok()?,
        last: last.trim().parse().ok()?,
        total,
    })
}

pub fn content_range(headers: &HeaderMap) -> Option<ContentRange> {
    headers
        .get(reqwest::header::CONTENT_RANGE)?
        .to_str()
        .ok()
        .and_then(parse_content_range)
}

pub fn text(headers: &HeaderMap, name: impl reqwest::header::AsHeaderName) -> Option<String> {
    headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned)
}

/// `Retry-After` as seconds or an HTTP date.
pub fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let date = httpdate::parse_http_date(value).ok()?;
    Some(date.duration_since(SystemTime::now()).unwrap_or(Duration::ZERO))
}

/// A strong `ETag` can be sent as `If-Range`; a weak one (`W/"…"`) can't.
pub fn is_strong_etag(etag: &str) -> bool {
    !etag.trim().is_empty() && !etag.starts_with("W/")
}

pub fn is_html(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("html"))
}

/// Statuses that mean "try again later" rather than "no".
pub const fn is_temporary(code: u16) -> bool {
    matches!(code, 408 | 425 | 429 | 500..=599)
}

const CHALLENGE_MARKERS: [&str; 4] = ["challenge-platform", "cf-chl-", "cf_chl_", "Just a moment..."];
const QUOTA_MARKERS: [&str; 4] = [
    "quotaexceeded",
    "quota exceeded",
    "download quota",
    "quota for this file",
];
const BODY_PEEK: usize = 32 * 1024;
const DESCRIBE_MAX_LENGTH: u64 = 4096;

/// Turns an error reply into its error, reading a little of the body: servers often write the reason there, and a
/// Cloudflare check is told by its page.
pub async fn error_from_response(mut response: Response) -> DownloadError {
    let code = response.status().as_u16();
    let headers = response.headers().clone();
    let head = format!("HTTP {code} {}", response.status().canonical_reason().unwrap_or(""))
        .trim()
        .to_owned();
    let mut body = Vec::new();
    let wanted = wants_body(&headers, code, response.content_length());
    while wanted && body.len() < BODY_PEEK {
        match response.chunk().await {
            Ok(Some(chunk)) => body.extend_from_slice(&chunk),
            _ => break,
        }
    }
    if is_challenge(&headers, code, &body) {
        return DownloadError::Challenge {
            code,
            message: format!("HTTP {code}: Cloudflare bot check"),
        };
    }
    let message = describe(&head, &headers, response.content_length(), &body);
    if is_quota(code, &body) {
        return DownloadError::Quota { code, message };
    }
    if is_temporary(code) {
        DownloadError::Network {
            message,
            cause: NetCause::Status,
            http_code: code,
            retry_after: retry_after(&headers),
        }
    } else {
        DownloadError::Http { code, message }
    }
}

fn wants_body(headers: &HeaderMap, code: u16, length: Option<u64>) -> bool {
    let content_type = text(headers, CONTENT_TYPE).unwrap_or_default().to_ascii_lowercase();
    let textual = content_type.starts_with("text/") || content_type.contains("json") || content_type.contains("xml");
    (textual && length.is_none_or(|l| l <= DESCRIBE_MAX_LENGTH)) || is_cloudflare_check_candidate(headers, code)
}

/// Google Drive and similar services refuse a file for a while once it was downloaded too often.
fn is_quota(code: u16, body: &[u8]) -> bool {
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    code == 403 && QUOTA_MARKERS.iter().any(|marker| text.contains(marker))
}

fn is_cloudflare_check_candidate(headers: &HeaderMap, code: u16) -> bool {
    matches!(code, 403 | 429 | 503)
        && text(headers, SERVER).is_some_and(|s| s.to_ascii_lowercase().contains("cloudflare"))
        && is_html(headers)
}

fn is_challenge(headers: &HeaderMap, code: u16, body: &[u8]) -> bool {
    if text(headers, "cf-mitigated").is_some_and(|v| v.eq_ignore_ascii_case("challenge")) {
        return true;
    }
    if !is_cloudflare_check_candidate(headers, code) {
        return false;
    }
    let page = String::from_utf8_lossy(body);
    CHALLENGE_MARKERS.iter().any(|marker| page.contains(marker))
}

/// `HTTP 429 Too Many Requests: <the server's short text>`.
fn describe(head: &str, headers: &HeaderMap, length: Option<u64>, body: &[u8]) -> String {
    if body.is_empty() || !wants_body(headers, 0, length) {
        return head.to_owned();
    }
    let raw = String::from_utf8_lossy(&body[..body.len().min(2048)]);
    let mut plain = String::with_capacity(raw.len());
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                plain.push(' ');
            }
            _ if !in_tag => plain.push(c),
            _ => {}
        }
    }
    let words: Vec<&str> = plain.split_whitespace().collect();
    let short: String = words.join(" ").chars().take(300).collect();
    if short.is_empty() {
        head.to_owned()
    } else {
        format!("{head}: {short}")
    }
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;

    use super::*;

    #[test]
    fn content_ranges() {
        assert_eq!(
            parse_content_range("bytes 0-99/1000"),
            Some(ContentRange {
                first: 0,
                last: 99,
                total: Some(1000)
            })
        );
        assert_eq!(parse_content_range("BYTES 5-9/*").map(|r| r.total), Some(None));
        assert_eq!(parse_content_range("bytes */1000"), None);
        assert_eq!(parse_content_range("items 0-1/2"), None);
    }

    #[test]
    fn retry_after_as_seconds_or_date() {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, HeaderValue::from_static("60"));
        assert_eq!(retry_after(&headers), Some(Duration::from_secs(60)));
        headers.insert(RETRY_AFTER, HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT"));
        assert_eq!(retry_after(&headers), Some(Duration::ZERO));
        headers.insert(RETRY_AFTER, HeaderValue::from_static("soon"));
        assert_eq!(retry_after(&headers), None);
    }

    #[test]
    fn a_used_up_quota_is_told_from_an_expired_link() {
        let drive = br#"{"error":{"code":403,"message":"The download quota for this file has been exceeded.",
            "errors":[{"domain":"usageLimits","reason":"downloadQuotaExceeded"}]}}"#;
        assert!(is_quota(403, drive));
        assert!(!is_quota(404, drive));
        assert!(!is_quota(
            403,
            b"<Error><Code>AccessDenied</Code><Message>Request has expired</Message></Error>"
        ));
    }

    #[test]
    fn descriptions_strip_markup() {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
        let text = describe("HTTP 429", &headers, Some(40), b"<html><b>Slow</b>   down</html>");
        assert_eq!(text, "HTTP 429: Slow down");
        assert!(is_strong_etag("\"v1\"") && !is_strong_etag("W/\"v1\""));
    }
}
