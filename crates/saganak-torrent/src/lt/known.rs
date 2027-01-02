//! What the actor keeps of each torrent in the session.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;

use saganak_domain::torrent::PieceOrder;
use saganak_lt::{LtPart, LtSession, LtState};
use tokio::time::Instant;

use super::convert::count;
use crate::TorrentError;
use crate::change::Terms;
use crate::command::Reply;
use crate::details::{PeerRow, PieceMap};
use crate::snapshot::Detail;

/// How many of the peers others named are kept in mind.
const MOST_NAMED: usize = 500;

pub(super) struct Shape {
    pub sizes: Vec<u64>,
    pub total: u64,
    pub pieces: u32,
    pub piece_len: u32,
    pub private: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Adding,
    /// libtorrent didn't take it.
    Refused,
    /// Also while its files are checked only to rest afterwards.
    Running,
    Pausing,
    Paused,
}

/// What waits until fewer torrents are being checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Turn {
    None,
    /// To go on; libtorrent has it paused.
    Go,
    Recheck,
}

/// Questions whose answer comes with a later alert.
pub(super) enum Ask {
    Pieces {
        reply: Reply<PieceMap>,
        map: Option<(Arc<[u8]>, u32)>,
        arriving: Option<Arc<[u32]>>,
    },
    Peers(Reply<Vec<PeerRow>>),
    Availability(Reply<Vec<i32>>),
}

impl Ask {
    pub(super) fn dismiss(self) {
        match self {
            Self::Pieces { reply, .. } => drop(reply.send(Err(TorrentError::NotLoaded))),
            Self::Peers(reply) => drop(reply.send(Err(TorrentError::NotLoaded))),
            Self::Availability(reply) => drop(reply.send(Err(TorrentError::NotLoaded))),
        }
    }
}

/// How a torrent is to be in the session.
pub(super) struct Wish {
    pub terms: Terms,
    /// libtorrent's priority of each file.
    pub levels: Vec<u8>,
    pub order: PieceOrder,
    pub paused: bool,
}

#[allow(clippy::struct_excessive_bools)]
pub(super) struct Known {
    pub id: u32,
    pub terms: Terms,
    /// Peers its trackers named, the newest last.
    pub named: VecDeque<SocketAddr>,
    pub levels: Vec<u8>,
    pub order: PieceOrder,
    pub shape: Arc<Shape>,
    /// The tick the user paused it in.
    pub paused_at: Option<u64>,
    pub stage: Stage,
    pub turn: Turn,
    /// libtorrent knows which pieces are here. Until then nothing may be remembered of it.
    pub checked: bool,
    /// Its check reads every piece, as far as that is known.
    pub reads_all: bool,
    pub added_at: Instant,
    pub trouble: Option<String>,
    pub state: LtState,
    pub detail: Detail,
    pub counts: Counts,
    /// For how many pieces the files last got their names; it isn't finished before that is done for all.
    pub reconciled: Option<i32>,
    /// How many pieces were here at each question for the files' progress that isn't answered yet.
    pub asked_files: VecDeque<i32>,
    pub files: Arc<[u64]>,
    pub parts: Vec<LtPart>,
    /// And for how many pieces they were made.
    pub buckets: Option<(i32, Arc<[u8]>)>,
    pub saved_at: Instant,
    pub dirty: bool,
    pub saving: bool,
    pub connections: i32,
    pub asks: Vec<Ask>,
}

impl Known {
    pub(super) fn new(id: u32, wish: Wish, shape: Arc<Shape>, tick: u64, connections: i32) -> Self {
        Self {
            id,
            terms: wish.terms,
            named: VecDeque::new(),
            levels: wish.levels,
            order: wish.order,
            shape,
            paused_at: wish.paused.then_some(tick),
            stage: Stage::Adding,
            turn: Turn::None,
            checked: false,
            reads_all: false,
            added_at: Instant::now(),
            trouble: None,
            state: LtState::default(),
            detail: Detail::List,
            counts: Counts::default(),
            reconciled: None,
            asked_files: VecDeque::new(),
            files: Arc::default(),
            parts: Vec::new(),
            buckets: None,
            saved_at: Instant::now(),
            dirty: false,
            saving: false,
            connections,
            asks: Vec::new(),
        }
    }

    /// libtorrent stopped it over an error; only adding it anew gets it going.
    pub(super) const fn failed(&self) -> bool {
        self.trouble.is_some() || !self.state.error.is_empty()
    }

    pub(super) fn is_checking(&self) -> bool {
        self.turn == Turn::None && !self.checked && self.reads_all && self.stage == Stage::Running && !self.failed()
    }

    pub(super) fn to_be_checked(&self) -> bool {
        self.turn != Turn::None || self.is_checking()
    }

    pub(super) fn keep_named(&mut self, peers: &[SocketAddr]) {
        for peer in peers {
            if !self.named.contains(peer) {
                self.named.push_back(*peer);
            }
        }
        let over = self.named.len().saturating_sub(MOST_NAMED);
        self.named.drain(..over);
    }

    /// Asks how much of each file is here.
    pub(super) fn ask_files(&mut self, lt: &LtSession) {
        if lt.post_files(self.id).is_ok() {
            self.asked_files.push_back(self.state.pieces);
        }
    }

    pub(super) fn dismiss(&mut self) {
        for ask in self.asks.drain(..) {
            ask.dismiss();
        }
    }
}

/// libtorrent counts from zero again each time a torrent goes on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sum {
    before: i64,
    last: i64,
}

impl Sum {
    const fn take(&mut self, now: i64) {
        if now < self.last {
            self.before += self.last;
        }
        self.last = now;
    }

    const fn all(self) -> i64 {
        self.before + self.last
    }
}

/// What went to peers and came from them since the torrent was added or last checked, and how much of it was of use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    up: Sum,
    down: Sum,
    wasted: Sum,
    /// What had come and what was wasted when the count began.
    from: (i64, i64),
}

impl Counts {
    /// Has to see every state, or a count that began anew could be missed.
    pub(super) const fn take(&mut self, state: &LtState) {
        self.up.take(state.uploaded);
        self.down.take(state.downloaded);
        self.wasted.take(state.failed + state.redundant);
    }

    pub(super) fn uploaded(&self) -> u64 {
        count(self.up.all())
    }

    /// Everything that came, and the part that was of use.
    pub(super) fn downloaded(&self) -> (u64, u64) {
        let (all, wasted) = (self.down.all() - self.from.0, self.wasted.all() - self.from.1);
        (count(all), count(all - wasted))
    }

    pub(super) const fn restart(&mut self) {
        self.from = (self.down.all(), self.wasted.all());
    }
}
