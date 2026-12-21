//! Torrent downloads on top of `librqbit`.

#[cfg(windows)]
use aws_lc_sys as _;
use librqbit as _;
use librqbit_sha1_wrapper as _;

mod bencode;
pub mod blocklist;
pub mod config;
mod error;
pub mod meta;
mod options;
pub mod ports;

pub use options::session_options;

pub use error::TorrentError;
