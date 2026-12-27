use reqwest::header::CONTENT_RANGE;

use crate::client::{RangeRequest, Response};
use crate::error::{DownloadError, NetCause};
use crate::headers::{self, ContentRange};

/// The most bytes read over to get to a part when the server sends the whole file.
const MOST_SKIPPED: u64 = 16 << 20;

/// The part of a reply that was asked for: all of a 206, or the wanted bytes out of a whole file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slice {
    skip: u64,
    /// Bytes still to come; `None` when no range was asked for.
    left: Option<u64>,
}

impl Slice {
    pub fn of(response: &Response, asked: Option<&RangeRequest>) -> Result<Self, DownloadError> {
        let Some(asked) = asked else {
            return Ok(Self { skip: 0, left: None });
        };
        let length = response.content_length();
        if response.status().as_u16() != 206 {
            return Self::out_of_whole(length, asked);
        }
        let range = headers::content_range(response.headers());
        Self::out_of_part(range, length, asked).ok_or_else(|| {
            let header = headers::text(response.headers(), CONTENT_RANGE).unwrap_or_default();
            DownloadError::network(format!("The server returned a wrong range: {header}"), NetCause::Other)
        })
    }

    fn out_of_part(range: Option<ContentRange>, length: Option<u64>, asked: &RangeRequest) -> Option<Self> {
        let wanted = asked
            .last
            .map(|last| last.saturating_add(1).saturating_sub(asked.first));
        let left = match range {
            Some(range) if range.first == asked.first => {
                let end = range.total.unwrap_or(range.last + 1);
                let there = end.saturating_sub(asked.first);
                wanted.map_or(there, |wanted| wanted.min(there))
            }
            None if length.is_some() && length == wanted => length?,
            _ => return None,
        };
        Some(Self {
            skip: 0,
            left: Some(left),
        })
    }

    fn out_of_whole(length: Option<u64>, asked: &RangeRequest) -> Result<Self, DownloadError> {
        if asked.first > MOST_SKIPPED {
            return Err(DownloadError::ResumeUnsupported(
                "The server sends the whole file for every part".into(),
            ));
        }
        let end = match (asked.last.map(|last| last.saturating_add(1)), length) {
            (Some(end), Some(length)) => Some(end.min(length)),
            (end, length) => end.or(length),
        };
        if end.is_some_and(|end| end <= asked.first) {
            return Err(DownloadError::network(
                "The server's file ends before the part asked for",
                NetCause::Other,
            ));
        }
        Ok(Self {
            skip: asked.first,
            left: end.map(|end| end - asked.first),
        })
    }

    /// The wanted bytes still to come, when that is known.
    pub const fn left(&self) -> Option<u64> {
        self.left
    }

    /// The wanted bytes of the next piece.
    pub fn take<'a>(&mut self, piece: &'a [u8]) -> &'a [u8] {
        let skipped = usize::try_from(self.skip).unwrap_or(usize::MAX).min(piece.len());
        self.skip -= skipped as u64;
        let rest = &piece[skipped..];
        let Some(left) = &mut self.left else { return rest };
        let taken = usize::try_from(*left).unwrap_or(usize::MAX).min(rest.len());
        *left -= taken as u64;
        &rest[..taken]
    }

    /// Everything asked for has arrived; the rest needn't be read.
    pub fn is_full(&self) -> bool {
        self.left == Some(0)
    }

    /// Fails when the reply ended early.
    pub fn end(&self) -> Result<(), DownloadError> {
        if self.left.is_none_or(|left| left == 0) {
            return Ok(());
        }
        Err(DownloadError::network(
            "The server closed the connection early",
            NetCause::Closed,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(mut slice: Slice, pieces: &[&[u8]]) -> (Vec<u8>, bool) {
        let mut body = Vec::new();
        for piece in pieces {
            body.extend_from_slice(slice.take(piece));
            if slice.is_full() {
                break;
            }
        }
        (body, slice.end().is_ok())
    }

    #[test]
    fn takes_the_wanted_bytes_out_of_a_whole_file() {
        let asked = RangeRequest::closed(4, 8);
        let slice = Slice::out_of_whole(Some(12), &asked).unwrap();
        assert_eq!(
            read(slice.clone(), &[b"012", b"34567", b"89ab"]),
            (b"45678".to_vec(), true)
        );
        assert_eq!(read(slice, &[b"012", b"345"]), (b"45".to_vec(), false));
        let tail = Slice::out_of_whole(Some(6), &asked).unwrap();
        assert_eq!(read(tail, &[b"012345"]), (b"45".to_vec(), true));
        assert!(Slice::out_of_whole(Some(4), &asked).is_err());
        assert!(matches!(
            Slice::out_of_whole(None, &RangeRequest::closed(MOST_SKIPPED + 1, MOST_SKIPPED + 9)),
            Err(DownloadError::ResumeUnsupported(_))
        ));
    }

    #[test]
    fn a_partial_reply_must_hold_the_range_asked_for() {
        let asked = RangeRequest::closed(4, 8);
        let range = |first, last, total| Some(ContentRange { first, last, total });
        let left = |range, length| Slice::out_of_part(range, length, &asked).and_then(|s| s.left);
        assert_eq!(left(range(4, 8, Some(20)), Some(5)), Some(5));
        assert_eq!(left(range(4, 6, Some(7)), Some(3)), Some(3), "the file ends there");
        assert_eq!(
            left(range(4, 5, Some(20)), Some(2)),
            Some(5),
            "a short reply isn't enough"
        );
        assert_eq!(left(range(4, 5, None), None), Some(2));
        assert_eq!(left(range(0, 4, Some(20)), Some(5)), None);
        assert_eq!(left(None, Some(5)), Some(5));
        assert_eq!(left(None, Some(20)), None);
        let short = Slice::out_of_part(range(4, 5, Some(20)), None, &asked).unwrap();
        assert_eq!(read(short, &[b"45"]), (b"45".to_vec(), false));
    }

    #[test]
    fn a_reply_without_a_range_is_taken_as_it_comes() {
        let slice = Slice { skip: 0, left: None };
        assert_eq!(read(slice, &[b"ab", b"cd"]), (b"abcd".to_vec(), true));
    }
}
