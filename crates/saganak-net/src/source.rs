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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use saganak_domain::request::RequestOptions;

    use super::*;
    use crate::client::{ClientConfig, HttpClient};

    #[derive(Default)]
    struct Letters {
        asked: Mutex<Vec<Option<RangeRequest>>>,
    }

    impl ReplySource for Letters {
        fn get(
            &self,
            range: Option<RangeRequest>,
        ) -> Pin<Box<dyn Future<Output = Result<Reply, DownloadError>> + Send + '_>> {
            self.asked.lock().unwrap().push(range);
            let pieces = [Ok(Bytes::from_static(b"cd")), Ok(Bytes::from_static(b"ef"))];
            let body: ByteStream = Box::pin(futures_util::stream::iter(pieces));
            Box::pin(async { Ok(Reply::part(2, 5, 10, body)) })
        }
    }

    #[tokio::test]
    async fn a_source_answers_in_place_of_a_server() {
        const URL: &str = "device://ab/cd/0";
        let range = RangeRequest {
            if_range: Some("\"a-1\"".into()),
            ..RangeRequest::closed(2, 5)
        };
        let plain = HttpClient::new(&ClientConfig::default()).unwrap();
        let request = plain.get(URL, &RequestOptions::default(), Some(&range));
        assert!(plain.send(request).await.is_err(), "nothing else knows such an address");

        let letters = Arc::new(Letters::default());
        let client = plain.with_source(letters.clone()).with_new_connections().unwrap();
        let request = client.get(URL, &RequestOptions::default(), Some(&range));
        let mut response = client.send(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let mut got = Vec::new();
        while let Some(piece) = response.chunk().await.unwrap() {
            got.extend_from_slice(&piece);
        }
        assert_eq!(got, b"cdef");
        assert_eq!(*letters.asked.lock().unwrap(), [Some(range)]);
    }
}
