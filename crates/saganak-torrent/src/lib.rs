//! Torrent downloads on top of `librqbit`.

#[cfg(windows)]
use aws_lc_sys as _;
use librqbit as _;
use librqbit_http as _;
use librqbit_sha1_wrapper as _;

mod arriving;
mod bencode;
pub mod bitv;
pub mod blocklist;
pub mod blocklist_file;
mod budget;
pub mod command;
pub mod config;
mod counted;
pub mod details;
mod engine;
mod error;
mod lease;
pub mod limits;
pub mod lookup;
pub mod meta;
mod options;
mod pauses;
mod pieces;
pub mod ports;
pub mod readd;
mod recheck;
pub mod relay;
pub mod sample;
pub mod scrape;
pub mod snapshot;
pub mod splitter;
pub mod status;
pub mod storage;

pub use budget::{PausedBudget, to_release};
pub use engine::EngineHandle;
pub use lease::{Lease, LeaseKind};
pub use options::session_options;
pub use pieces::buckets;

pub use error::TorrentError;
