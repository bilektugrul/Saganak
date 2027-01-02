//! The service's tests in one program: they run side by side and link once.

#[cfg(feature = "torrent")]
#[path = "../common/mod.rs"]
mod common;
mod helpers;
#[cfg(feature = "torrent")]
mod import;
mod network_rules;
mod receiver;
mod requests;
#[cfg(unix)]
mod script_helpers;
mod service;
#[cfg(feature = "torrent")]
mod torrent;
#[cfg(feature = "torrent")]
mod torrent_accept;
#[cfg(feature = "torrent")]
mod torrent_core;
#[cfg(feature = "torrent")]
mod torrent_details;
#[cfg(feature = "torrent")]
mod torrent_disk;
#[cfg(feature = "torrent")]
mod torrent_filter;
#[cfg(feature = "torrent")]
mod torrent_port;
#[cfg(feature = "torrent")]
mod torrent_proxy;
#[cfg(feature = "torrent")]
mod torrent_seeding;
#[cfg(all(windows, feature = "torrent"))]
mod torrent_share;
#[cfg(feature = "torrent")]
mod torrent_trackers;
#[cfg(feature = "torrent")]
mod torrent_update;
