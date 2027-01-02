//! HTTP for downloads: the client, error kinds, response helpers and the probe that looks at a link first.

pub mod addr;
mod client;
pub mod countries;
mod decode;
pub mod diagnose;
mod dns;
mod dns_wire;
mod error;
mod ftp;
pub mod headers;
pub mod hold;
pub mod iface;
pub mod natpmp;
mod probe;
pub mod sites;
mod slice;
mod source;
pub mod tunnel;
pub mod zip;

pub use client::{AddressFilter, ClientConfig, HttpClient, ProxyChoice, ProxyLookup, RangeRequest, Request, Response};
pub use decode::{Decoder, Encoding};
pub use dns::{DnsConfig, FallbackResolver, FilteredResolver};
pub use error::{DownloadError, NetCause};
pub use probe::{ProbeResult, Prober};
pub use slice::Slice;
pub use source::{ByteStream, Reply, ReplySource};
