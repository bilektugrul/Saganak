//! Changes to a running torrent's limits, peers or trackers.

use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Limits {
        down: Option<NonZeroU32>,
        up: Option<NonZeroU32>,
    },
    /// 0 follows the settings.
    PeerLimit(u16),
    AddPeers(Vec<SocketAddr>),
    /// The `.torrent` rewritten with other trackers or web seeds.
    SetTorrent(Arc<Vec<u8>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Unchanged,
    Readded,
    /// The files are being checked; it follows by itself afterwards.
    Deferred,
    /// The torrent is paused and takes the change along when it resumes.
    AfterResume,
}

/// What a torrent is added with, kept so it can be added again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Terms {
    pub bytes: Arc<Vec<u8>>,
    pub peers: Vec<SocketAddr>,
    pub down_bps: Option<NonZeroU32>,
    pub up_bps: Option<NonZeroU32>,
    pub peer_limit: u16,
}

impl Terms {
    /// Whether anything changed.
    pub(crate) fn take(&mut self, change: Change) -> bool {
        let before = self.clone();
        match change {
            Change::Limits { down, up } => {
                self.down_bps = down;
                self.up_bps = up;
            }
            Change::PeerLimit(limit) => self.peer_limit = limit,
            Change::AddPeers(peers) => {
                for peer in peers {
                    if !self.peers.contains(&peer) {
                        self.peers.push(peer);
                    }
                }
            }
            Change::SetTorrent(bytes) => self.bytes = bytes,
        }
        *self != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_note_real_changes_only() {
        let peer = |port| SocketAddr::from(([192, 0, 2, 1], port));
        let mut terms = Terms {
            bytes: Arc::new(vec![1]),
            peers: vec![peer(1)],
            down_bps: None,
            up_bps: None,
            peer_limit: 0,
        };
        assert!(!terms.take(Change::AddPeers(vec![peer(1)])));
        assert!(terms.take(Change::AddPeers(vec![peer(1), peer(2), peer(2)])));
        assert_eq!(terms.peers, [peer(1), peer(2)]);
        assert!(!terms.take(Change::SetTorrent(Arc::new(vec![1]))));
        assert!(terms.take(Change::SetTorrent(Arc::new(vec![2]))));
        assert!(!terms.take(Change::PeerLimit(0)));
        let down = NonZeroU32::new(5);
        assert!(terms.take(Change::Limits { down, up: None }));
        assert!(!terms.take(Change::Limits { down, up: None }));
    }
}
