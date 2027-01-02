//! A local torrent swarm for tests: a tracker, seeders and content with known bytes. Nothing leaves 127.0.0.1.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

pub mod bencode;
mod child;
mod content;
mod faults;
mod peer;
mod socks;
mod tracker;
mod udp_tracker;

pub use child::{is_child, run_child};
pub use content::{Content, NAME, file_bytes, hex, layout, made_private, make_content};
pub use faults::{Quota, disk_full, redirecting_tracker};
pub use peer::{Behaviour, Block, Peer, PeerOptions, Served, Shown, fetch};
pub use socks::{TestProxy, http_connect, socks4, socks5};
pub use tracker::{Announce, Tracker};
pub use udp_tracker::{Oddity, UdpSeen, UdpTracker};

/// The piece size test torrents use unless a test picks another.
pub const PIECE: u32 = 16 * 1024;

pub struct Swarm {
    pub tracker: Tracker,
    pub seeders: Vec<Peer>,
    pub content: Content,
    served: Arc<Served>,
}

impl Swarm {
    /// Content with these files, a tracker that knows the seeders, and `seeders` peers that have all of it.
    pub async fn new(files: &[(&str, u64)], seeders: usize) -> Self {
        Self::with(files, seeders, PeerOptions::default()).await
    }

    /// One seeder and pieces of this size.
    pub async fn in_pieces(files: &[(&str, u64)], piece_length: u32) -> Self {
        Self::start(files, piece_length, 1, PeerOptions::default()).await
    }

    pub async fn with(files: &[(&str, u64)], seeders: usize, options: PeerOptions) -> Self {
        Self::start(files, PIECE, seeders, options).await
    }

    async fn start(files: &[(&str, u64)], piece_length: u32, seeders: usize, options: PeerOptions) -> Self {
        let tracker = Tracker::start().await;
        let content = make_content(files, piece_length, &[tracker.url()]);
        let mut swarm = Self {
            tracker,
            seeders: Vec::with_capacity(seeders),
            served: Served::of(&content),
            content,
        };
        for _ in 0..seeders {
            swarm.add_seeder(options).await;
        }
        swarm
    }

    pub async fn add_seeder(&mut self, options: PeerOptions) {
        let anywhere = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let seeder = Peer::serve(anywhere, Arc::clone(&self.served), options)
            .await
            .expect("a peer on a free port");
        self.tracker.add_peer(self.content.info_hash, seeder.addr);
        self.seeders.push(seeder);
    }

    /// Ends the seeders; the tracker forgets them too.
    pub fn stop_seeders(&mut self) {
        for seeder in self.seeders.drain(..) {
            self.tracker.remove_peer(self.content.info_hash, seeder.addr);
            seeder.stop();
        }
    }

    /// Downloads from whoever announced to the tracker, once the seeders are gone; returns the bytes it got within
    /// `most`.
    pub async fn leech(&self, most: Duration) -> u64 {
        let end = Instant::now() + most;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return 0;
            }
            if let Some(from) = self.tracker.peers(self.content.info_hash).pop() {
                return fetch(from, &self.served, left).await;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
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
