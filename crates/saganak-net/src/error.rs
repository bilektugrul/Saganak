use std::time::Duration;

use saganak_domain::download::ErrorKind;

/// What failed below HTTP; tells a dropped connection from one that never opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetCause {
    Connect,
    Timeout,
    /// The connection opened but closed without a full reply.
    Closed,
    /// The server answered with an HTTP status.
    Status,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DownloadError {
    /// A temporary failure; retried.
    #[error("{message}")]
    Network {
        message: String,
        cause: NetCause,
        /// 0 when no status arrived.
        http_code: u16,
        /// The wait the server asked for with `Retry-After`.
        retry_after: Option<Duration>,
    },
    /// A permanent error status (403, 404, 410, …); usually the link has expired.
    #[error("{message}")]
    Http { code: u16, message: String },
    /// A bot check (Cloudflare) that wants a person in a browser.
    #[error("{message}")]
    Challenge { code: u16, message: String },
    /// The file was downloaded too often lately, so the server refuses it for a while; the link still works.
    #[error("{message}")]
    Quota { code: u16, message: String },
    /// The file on the server changed while it was downloading.
    #[error("{0}")]
    FileChanged(String),
    /// The server stopped allowing ranges, so the download can't continue where it left off.
    #[error("{0}")]
    ResumeUnsupported(String),
    /// Writing to disk failed (no space, no permission, …).
    #[error("{0}")]
    Storage(String),
    /// The torrent is damaged or the torrent engine failed.
    #[error("{0}")]
    Torrent(String),
    /// A torrent's files are no longer where they were saved.
    #[error("{0}")]
    MissingFiles(String),
    /// The device that offered the file no longer gives it; the text is the reason's code.
    #[error("{0}")]
    OfferEnded(String),
    #[error("{0}")]
    Unknown(String),
}

impl DownloadError {
    pub fn network(message: impl Into<String>, cause: NetCause) -> Self {
        Self::Network {
            message: message.into(),
            cause,
            http_code: 0,
            retry_after: None,
        }
    }

    pub const fn is_retryable(&self) -> bool {
        matches!(self, Self::Network { .. })
    }

    /// The status the server sent, if any.
    pub const fn http_code(&self) -> u16 {
        match self {
            Self::Network { http_code, .. } => *http_code,
            Self::Http { code, .. } | Self::Challenge { code, .. } | Self::Quota { code, .. } => *code,
            _ => 0,
        }
    }

    /// The wait the server asked for.
    pub const fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Network { retry_after, .. } => *retry_after,
            _ => None,
        }
    }

    pub const fn is_link_expired(&self) -> bool {
        matches!(
            self,
            Self::Http {
                code: 401 | 403 | 404 | 410,
                ..
            }
        )
    }

    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::Network { .. } => ErrorKind::Network,
            Self::Http { .. } if self.is_link_expired() => ErrorKind::LinkExpired,
            Self::Http { .. } => ErrorKind::Http,
            Self::Challenge { .. } => ErrorKind::Challenge,
            Self::Quota { .. } => ErrorKind::Quota,
            Self::FileChanged(_) => ErrorKind::FileChanged,
            Self::ResumeUnsupported(_) => ErrorKind::ResumeUnsupported,
            Self::Storage(_) => ErrorKind::Storage,
            Self::Torrent(_) => ErrorKind::Torrent,
            Self::MissingFiles(_) => ErrorKind::MissingFiles,
            Self::OfferEnded(_) => ErrorKind::OfferEnded,
            Self::Unknown(_) => ErrorKind::Unknown,
        }
    }
}

impl From<reqwest::Error> for DownloadError {
    fn from(error: reqwest::Error) -> Self {
        if error.is_builder() {
            return Self::Unknown(format!("Invalid request: {error}"));
        }
        let cause = if error.is_timeout() {
            NetCause::Timeout
        } else if error.is_connect() {
            NetCause::Connect
        } else if error.is_request() || error.is_body() {
            NetCause::Closed
        } else {
            NetCause::Other
        };
        Self::network(describe_chain(&error), cause)
    }
}

#[cfg(feature = "browser-tls")]
impl From<wreq::Error> for DownloadError {
    fn from(error: wreq::Error) -> Self {
        if error.is_builder() {
            return Self::Unknown(format!("Invalid request: {error}"));
        }
        let cause = if error.is_timeout() {
            NetCause::Timeout
        } else if error.is_connect() || error.is_dns() || error.is_tls() {
            NetCause::Connect
        } else if error.is_request() || error.is_body() || error.is_connection_reset() {
            NetCause::Closed
        } else {
            NetCause::Other
        };
        Self::network(describe_chain(&error), cause)
    }
}

/// The error and its causes on one line: reqwest's own text alone is often just "error sending request".
fn describe_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let part = cause.to_string();
        if !text.contains(&part) {
            text.push_str(": ");
            text.push_str(&part);
        }
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_codes() {
        let gone = DownloadError::Http {
            code: 410,
            message: "HTTP 410".into(),
        };
        assert!(gone.is_link_expired());
        assert_eq!(gone.kind(), ErrorKind::LinkExpired);
        assert_eq!(
            DownloadError::Http {
                code: 400,
                message: String::new()
            }
            .kind(),
            ErrorKind::Http
        );
        let used_up = DownloadError::Quota {
            code: 403,
            message: String::new(),
        };
        assert!(!used_up.is_link_expired() && !used_up.is_retryable());
        assert_eq!((used_up.kind(), used_up.http_code()), (ErrorKind::Quota, 403));
        let busy = DownloadError::Network {
            message: "HTTP 429".into(),
            cause: NetCause::Status,
            http_code: 429,
            retry_after: Some(Duration::from_secs(5)),
        };
        assert!(busy.is_retryable());
        assert_eq!(busy.http_code(), 429);
    }
}
