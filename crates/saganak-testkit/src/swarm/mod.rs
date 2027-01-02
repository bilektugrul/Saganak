//! A local torrent swarm for tests: a tracker, seeders and content with known bytes. Nothing leaves 127.0.0.1.

#[cfg(windows)]
use aws_lc_sys as _;
use librqbit_core as _;
use librqbit_sha1_wrapper as _;

pub mod bencode;
mod child;
mod content;
mod faults;
mod peer;
mod seeder;
mod socks;
mod tracker;
mod udp_tracker;

pub use child::{is_child, run_child};
pub use content::{Content, NAME, file_bytes, hex, layout, made_private, make_content};
pub use faults::{Quota, disk_full, redirecting_tracker};
pub use peer::{Behaviour, Block, Peer, PeerOptions, Served, Shown, fetch};
pub use seeder::{Seeder, SeederOptions, leech, local_session};
pub use socks::{TestProxy, http_connect, socks4, socks5};
pub use tracker::{Announce, Tracker};
pub use udp_tracker::{Oddity, UdpSeen, UdpTracker};

/// The piece size test torrents use unless a test picks another.
pub const PIECE: u32 = 16 * 1024;

pub struct Swarm {
    pub tracker: Tracker,
    pub seeders: Vec<Seeder>,
    pub content: Content,
}

impl Swarm {
    /// Content with these files, a tracker that knows the seeders, and `seeders` sessions seeding it.
    pub async fn new(files: &[(&str, u64)], seeders: usize) -> Self {
        Self::with(files, seeders, SeederOptions::default()).await
    }

    /// One seeder and pieces of this size.
    pub async fn in_pieces(files: &[(&str, u64)], piece_length: u32) -> Self {
        Self::start(files, piece_length, 1, SeederOptions::default()).await
    }

    pub async fn with(files: &[(&str, u64)], seeders: usize, opts: SeederOptions) -> Self {
        Self::start(files, PIECE, seeders, opts).await
    }

    async fn start(files: &[(&str, u64)], piece_length: u32, seeders: usize, opts: SeederOptions) -> Self {
        let tracker = Tracker::start().await;
        let content = make_content(files, piece_length, &[tracker.url()]);
        let mut started = Vec::with_capacity(seeders);
        for _ in 0..seeders {
            let seeder = Seeder::start(&content, opts).await;
            tracker.add_peer(content.info_hash, seeder.addr);
            started.push(seeder);
        }
        Self {
            tracker,
            seeders: started,
            content,
        }
    }

    pub fn magnet(&self) -> String {
        format!(
            "magnet:?xt=urn:btih:{}&tr={}",
            hex(&self.content.info_hash),
            self.tracker.url()
        )
    }

    /// Changes every seeder's upload limit; `None` lifts it.
    pub fn limit(&self, upload_bps: Option<u32>) {
        for s in &self.seeders {
            s.limit(upload_bps);
        }
    }

    pub fn stop(self) {
        for s in self.seeders {
            s.stop();
        }
    }
}
