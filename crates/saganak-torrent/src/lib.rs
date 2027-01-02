//! Torrent downloads on top of `librqbit` or libtorrent, whichever is built in.

#[cfg(all(feature = "librqbit", feature = "libtorrent"))]
compile_error!("only one torrent engine can be built in");
#[cfg(not(any(feature = "librqbit", feature = "libtorrent")))]
compile_error!("a torrent engine has to be built in");

#[cfg(all(windows, feature = "librqbit"))]
use aws_lc_sys as _;
#[cfg(feature = "librqbit")]
use librqbit as _;
#[cfg(feature = "librqbit")]
use librqbit_http as _;
#[cfg(feature = "librqbit")]
use librqbit_sha1_wrapper as _;

pub mod announce;
pub mod bitv;
pub mod blocklist;
pub mod blocklist_file;
mod budget;
pub mod change;
pub mod command;
pub mod config;
pub mod details;
mod engine;
mod error;
mod lease;
pub mod limits;
pub mod lookup;
#[cfg(feature = "libtorrent")]
mod lt;
pub mod meta;
mod pauses;
mod pieces;
pub mod ports;
pub mod relay;
#[cfg(feature = "librqbit")]
mod rqbit;
pub mod sample;
pub mod scrape;
pub mod snapshot;
pub mod splitter;
pub mod status;
pub mod storage;

pub use budget::{PausedBudget, to_release};
pub use engine::EngineHandle;
pub use lease::{Lease, LeaseKind};
#[cfg(feature = "libtorrent")]
pub use lt::level;
pub use pieces::buckets;
#[cfg(feature = "librqbit")]
pub use rqbit::session_options;

pub use error::TorrentError;
