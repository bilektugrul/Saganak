//! Replies that don't come over HTTP.

use std::pin::Pin;

use bytes::Bytes;
use reqwest::StatusCode;
use reqwest::header::HeaderMap;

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

/// Gives a file in some way of its own.
pub trait ReplySource: Send + Sync {
    fn get(
        &self,
        range: Option<RangeRequest>,
    ) -> Pin<Box<dyn Future<Output = Result<Reply, DownloadError>> + Send + '_>>;
}
