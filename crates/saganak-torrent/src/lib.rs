//! Torrent downloads on top of `librqbit`.

#[cfg(windows)]
use aws_lc_sys as _;
use librqbit as _;
use librqbit_sha1_wrapper as _;

mod bencode;
pub mod blocklist;
pub mod command;
pub mod config;
mod engine;
mod error;
mod lease;
pub mod meta;
mod options;
mod pauses;
pub mod ports;
pub mod status;
pub mod storage;

pub use engine::EngineHandle;
pub use lease::{Lease, LeaseKind};
pub use options::session_options;

pub use error::TorrentError;
