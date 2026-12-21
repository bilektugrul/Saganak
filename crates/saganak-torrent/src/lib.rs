//! Torrent downloads on top of `librqbit`.

#[cfg(windows)]
use aws_lc_sys as _;
use librqbit as _;
use librqbit_sha1_wrapper as _;

mod error;

pub use error::TorrentError;
