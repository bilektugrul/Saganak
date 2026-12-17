//! HTTP for downloads: the client, error kinds, response helpers and the probe that looks at a link first.

mod client;
mod dns;
mod error;
pub mod headers;
mod probe;

pub use client::{ClientConfig, HttpClient, ProxyChoice, ProxyLookup, RangeRequest, Request, Response};
pub use dns::FallbackResolver;
pub use error::{DownloadError, NetCause};
pub use probe::{ProbeResult, Prober};
