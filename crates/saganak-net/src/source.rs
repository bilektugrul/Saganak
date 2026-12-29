//! Replies that don't come over HTTP.

use std::pin::Pin;

use bytes::Bytes;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, HeaderMap, HeaderValue};

use crate::client::RangeRequest;
use crate::error::DownloadError;

pub type ByteStream = Pin<Box<dyn futures_util::Stream<Item = Result<Bytes, DownloadError>> + Send>>;

/// A reply as HTTP would give it.
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub length: Option<u64>,
    pub body: ByteStream,
}

impl Reply {
    /// The bytes from `first` to `last` of a file of `total` bytes.
    pub fn part(first: u64, last: u64, total: u64, body: ByteStream) -> Self {
        let mut headers = HeaderMap::new();
        if let Ok(range) = HeaderValue::from_str(&format!("bytes {first}-{last}/{total}")) {
            headers.insert(CONTENT_RANGE, range);
        }
        Self {
            status: StatusCode::PARTIAL_CONTENT,
            headers,
            length: Some(last - first + 1),
            body,
        }
    }
}

/// Gives a file in some way of its own.
pub trait ReplySource: Send + Sync {
    fn get(
        &self,
        range: Option<RangeRequest>,
    ) -> Pin<Box<dyn Future<Output = Result<Reply, DownloadError>> + Send + '_>>;
}
