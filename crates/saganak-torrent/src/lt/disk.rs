//! libtorrent's disk work: a few threads that write blocks, hash pieces and read for peers. What is going on is kept in
//! a `Desk` behind one lock, which nobody holds while touching a file.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use saganak_lt::{DiskHost, LtAnswer, LtDiskError, LtLayout, LtProblem, SharedPtr};
use sha1::{Digest as _, Sha1};
use sha2::Sha256;
use tokio::sync::mpsc;

use super::check;
use crate::status::HashKey;
use crate::storage::{GIVE_UP_AFTER, RETRY_EVERY, StorageNote, StorageRegistry, space_problem};

pub(super) const BLOCK: u32 = 16 * 1024;
/// What may wait for a torrent whose disk has no room; twice that and blocks are turned away.
const STUCK: usize = 16 << 20;
/// The most written at once.
const MERGED: usize = 1 << 20;
/// Read at once while hashing; whole blocks.
const CHUNK: u32 = 256 * 1024;
/// How long a file another program holds is waited for.
const LOCKED_FOR: Duration = Duration::from_secs(60);

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where the answers go.
pub(super) trait Answers: Send + Sync {
    fn done(&self, answers: Vec<LtAnswer>);
    /// Less waits to be written again.
    fn drained(&self);
}

impl Answers for SharedPtr<DiskHost> {
    fn done(&self, answers: Vec<LtAnswer>) {
        (**self).done(answers);
    }

    fn drained(&self) {
        (**self).drained();
    }
}

/// What the actor knows of a torrent before it adds it.
pub(crate) struct Expected {
    /// The SHA-1 of every piece, one after another.
    pub hashes: Vec<u8>,
    /// After a crash, when the map of its pieces was written: files changed later are read whole.
    pub doubted_since: Option<SystemTime>,
}

fn problem(kind: LtDiskError, code: i32, file: u32) -> LtProblem {
    LtProblem {
        kind,
        code,
        file: i32::try_from(file).unwrap_or(0),
    }
}

fn answer(job: u64) -> LtAnswer {
    LtAnswer {
        job,
        problem: problem(LtDiskError::None, 0, 0),
        data: Vec::new(),
        more: Vec::new(),
        status: 0,
    }
}

fn failed(job: u64, problem: LtProblem) -> LtAnswer {
    LtAnswer { problem, ..answer(job) }
}

fn aborted(job: u64) -> LtAnswer {
    failed(job, problem(LtDiskError::Aborted, 0, 0))
}

/// An error and the file it is about.
pub(super) type FileError = (u32, io::Error);

pub(super) fn told((file, error): &FileError) -> LtProblem {
    let kind = match error.kind() {
        io::ErrorKind::NotFound => LtDiskError::NotFound,
        io::ErrorKind::StorageFull => LtDiskError::NoSpace,
        io::ErrorKind::UnexpectedEof => LtDiskError::Short,
        _ => LtDiskError::Other,
    };
    problem(kind, error.raw_os_error().unwrap_or(0), *file)
}

/// What a worker knows of a torrent without the desk.
#[derive(Clone)]
pub(super) struct Seen {
    pub key: HashKey,
    pub layout: Arc<LtLayout>,
    /// Where each file begins in the torrent.
    starts: Arc<[u64]>,
    /// The files that have their full length already.
    fitted: Arc<Mutex<BTreeSet<u32>>>,
}

impl Seen {
    fn new(layout: LtLayout) -> Self {
        let starts = layout.sizes.iter().scan(0_u64, |next, size| {
            let start = *next;
            *next += size;
            Some(start)
        });
        Self {
            key: layout.hash,
            starts: starts.collect(),
            fitted: Arc::default(),
            layout: Arc::new(layout),
        }
    }

    pub(super) fn start(&self, piece: u32) -> u64 {
        u64::from(piece) * u64::from(self.layout.piece_len)
    }

    pub(super) fn piece_len(&self, piece: u32) -> u32 {
        let left = self.layout.total.saturating_sub(self.start(piece));
        u32::try_from(left.min(u64::from(self.layout.piece_len))).unwrap_or(0)
    }

    /// Where a file begins and how long it is.
    pub(super) fn file(&self, file: u32) -> Option<(u64, u64)> {
        let i = file as usize;
        Some((*self.starts.get(i)?, *self.layout.sizes.get(i)?))
    }

    /// The files that `len` bytes from `at` are in: which, from where in it, and which of the bytes.
    fn spans(&self, at: u64, len: usize) -> impl Iterator<Item = (u32, u64, Range<usize>)> {
        let end = at + len as u64;
        let first = self.starts.partition_point(|start| *start <= at).saturating_sub(1);
        let files = self.starts.iter().zip(&self.layout.sizes).enumerate().skip(first);
        files
            .take_while(move |(_, (start, _))| **start < end)
            .filter_map(move |(i, (start, size))| {
                let (from, to) = (at.max(*start), end.min(start + size));
                let place = |p: u64| usize::try_from(p - at).ok();
                (from < to).then_some(())?;
                Some((u32::try_from(i).ok()?, from - start, place(from)?..place(to)?))
            })
    }

    /// Whether the torrent has these bytes in that piece.
    fn holds(&self, piece: u32, start: u32, len: usize) -> bool {
        u64::from(start) + len as u64 <= u64::from(self.piece_len(piece))
    }
}

/// The hash of a piece's first `next` bytes.
struct Running {
    sha: Sha1,
    next: u32,
}

#[derive(Clone)]
struct Block {
    job: u64,
    data: Arc<[u8]>,
}

#[derive(Clone, Copy)]
struct HashJob {
    job: u64,
    v1: bool,
    /// How many blocks also get a SHA-256.
    v2: u32,
}

#[derive(Default)]
struct Piece {
    /// Waiting or being written.
    blocks: BTreeMap<u32, Block>,
    /// A worker has it.
    busy: bool,
    queued: bool,
    hash: Option<HashJob>,
    running: Option<Running>,
    /// How far `running` is, also while a worker has it.
    hashed: u32,
    /// A block came again, so what was hashed may be something else than what is on the disk.
    doubted: bool,
    clears: Vec<u64>,
}

struct Stuck {
    since: Instant,
    next: Instant,
    limit: Duration,
}

struct Store {
    seen: Seen,
    pieces: HashMap<u32, Piece>,
    /// In the queue.
    waiting: usize,
    /// At the workers.
    running: usize,
    /// Of all blocks in `pieces`.
    bytes: usize,
    stuck: Option<Stuck>,
    stops: Vec<u64>,
    closed: bool,
}

enum Work {
    Piece {
        store: u64,
        piece: u32,
    },
    Read {
        store: u64,
        job: u64,
        piece: u32,
        start: u32,
        len: u32,
    },
    Hash2 {
        store: u64,
        job: u64,
        piece: u32,
        start: u32,
    },
    Check {
        store: u64,
        job: u64,
        resumed: bool,
        have: Vec<u8>,
    },
}

impl Work {
    const fn store(&self) -> u64 {
        match self {
            Self::Piece { store, .. }
            | Self::Read { store, .. }
            | Self::Hash2 { store, .. }
            | Self::Check { store, .. } => *store,
        }
    }

    const fn job(&self) -> Option<u64> {
        match self {
            Self::Piece { .. } => None,
            Self::Read { job, .. } | Self::Hash2 { job, .. } | Self::Check { job, .. } => Some(*job),
        }
    }
}

/// What a worker takes along for a piece.
struct Taken {
    seen: Seen,
    blocks: Vec<(u32, Block)>,
    running: Option<Running>,
}

/// Everything that waits or is being done. Its methods only keep the books: what is to be said is put aside and sent
/// by `Shared::with`, in order, before anybody else gets the desk.
struct Desk {
    /// Which store a storage number means now; libtorrent uses the numbers again.
    open: HashMap<u32, u64>,
    stores: HashMap<u64, Store>,
    next: u64,
    queue: VecDeque<Work>,
    /// Bytes waiting to be written, without those of stuck torrents.
    queued: usize,
    /// Somebody was told to wait until less is queued.
    owed: bool,
    closing: bool,
    answers: Vec<LtAnswer>,
    drained: bool,
    /// Torrents without work, and whether they left for good.
    rested: Vec<(HashKey, bool)>,
    woken: usize,
    /// How long after a write that found no room the next is tried, and when it is given up.
    again: Duration,
    give_up: Duration,
}

impl Desk {
    fn new(again: Duration, give_up: Duration) -> Self {
        Self {
            open: HashMap::new(),
            stores: HashMap::new(),
            next: 0,
            queue: VecDeque::new(),
            queued: 0,
            owed: false,
            closing: false,
            answers: Vec::new(),
            drained: false,
            rested: Vec::new(),
            woken: 0,
            again,
            give_up,
        }
    }

    fn open(&mut self, storage: u32, layout: LtLayout) {
        self.next += 1;
        self.open.insert(storage, self.next);
        let store = Store {
            seen: Seen::new(layout),
            pieces: HashMap::new(),
            waiting: 0,
            running: 0,
            bytes: 0,
            stuck: None,
            stops: Vec::new(),
            closed: false,
        };
        self.stores.insert(self.next, store);
    }

    /// The store libtorrent means, unless everything is being closed.
    fn meant(&self, storage: u32) -> Option<u64> {
        self.open.get(&storage).copied().filter(|_| !self.closing)
    }

    fn close(&mut self, storage: u32) {
        let Some(id) = self.open.remove(&storage) else {
            return;
        };
        if let Some(store) = self.stores.get_mut(&id) {
            store.closed = true;
        }
        self.give_up_stuck(id);
        self.settle(id);
    }

    fn push(&mut self, work: Work) {
        if let Some(store) = self.stores.get_mut(&work.store()) {
            store.waiting += 1;
            self.queue.push_back(work);
            self.woken += 1;
        }
    }

    /// Has a worker look at the piece, unless one does, or its disk has no room.
    fn wake(&mut self, id: u64, piece: u32) {
        let Some(store) = self.stores.get_mut(&id) else {
            return;
        };
        let stuck = store.stuck.is_some();
        if let Some(p) = store.pieces.get_mut(&piece)
            && !p.busy
            && !p.queued
            && !(stuck && !p.blocks.is_empty())
        {
            p.queued = true;
            self.push(Work::Piece { store: id, piece });
        }
    }

    fn wake_all(&mut self, id: u64) {
        let pieces: Vec<u32> = self
            .stores
            .get(&id)
            .map_or_default(|s| s.pieces.keys().copied().collect());
        for piece in pieces {
            self.wake(id, piece);
        }
    }

    fn grown(&mut self, id: u64, bytes: usize) {
        if let Some(store) = self.stores.get_mut(&id) {
            store.bytes += bytes;
            if store.stuck.is_none() {
                self.queued += bytes;
            }
        }
    }

    fn shrunk(&mut self, id: u64, bytes: usize) {
        if let Some(store) = self.stores.get_mut(&id) {
            store.bytes -= bytes;
            if store.stuck.is_none() {
                self.queued -= bytes;
            }
        }
    }

    /// Whether too much waits now.
    fn write(&mut self, storage: u32, job: u64, piece: u32, start: u32, data: &[u8], most: usize) -> bool {
        let Some((id, store)) = self
            .meant(storage)
            .and_then(|id| Some((id, self.stores.get_mut(&id)?)))
            .filter(|(_, s)| s.seen.holds(piece, start, data.len()))
        else {
            self.answers.push(aborted(job));
            return false;
        };
        let stuck = store.stuck.is_some();
        if stuck && store.bytes + data.len() > 2 * STUCK {
            self.answers.push(aborted(job));
            return true;
        }
        let p = store.pieces.entry(piece).or_default();
        let old = p.blocks.insert(start, Block { job, data: data.into() });
        p.doubted |= old.is_some() || start < p.hashed;
        self.grown(id, data.len());
        if let Some(old) = old {
            self.answers.push(answer(old.job));
            self.shrunk(id, old.data.len());
        }
        self.wake(id, piece);
        if stuck {
            return self.stores.get(&id).is_some_and(|s| s.bytes > STUCK);
        }
        let full = self.queued > most;
        self.owed |= full;
        full
    }

    fn hash(&mut self, storage: u32, piece: u32, hash: HashJob) {
        let Some((id, store)) = self
            .meant(storage)
            .and_then(|id| Some((id, self.stores.get_mut(&id)?)))
            .filter(|(_, s)| s.seen.piece_len(piece) > 0)
        else {
            self.answers.push(aborted(hash.job));
            return;
        };
        if let Some(old) = store.pieces.entry(piece).or_default().hash.replace(hash) {
            self.answers.push(aborted(old.job));
        }
        self.wake(id, piece);
    }

    /// A block that still waits to be written is answered at once, however slow the disk is.
    fn read(&mut self, storage: u32, job: u64, (piece, start, len): (u32, u32, u32)) {
        let waiting = self.meant(storage).and_then(|id| self.in_memory(id, piece, start, len));
        if let Some(data) = waiting {
            self.answers.push(LtAnswer { data, ..answer(job) });
            return;
        }
        self.add(storage, job, |store| Work::Read {
            store,
            job,
            piece,
            start,
            len,
        });
    }

    /// For work that is one job.
    fn add(&mut self, storage: u32, job: u64, make: impl FnOnce(u64) -> Work) {
        match self.meant(storage) {
            Some(store) => self.push(make(store)),
            None => self.answers.push(aborted(job)),
        }
    }

    fn clear(&mut self, storage: u32, piece: u32, job: u64) {
        let id = self.open.get(&storage).copied();
        let found = id.and_then(|id| Some((id, self.stores.get_mut(&id)?.pieces.get_mut(&piece)?)));
        let Some((id, p)) = found else {
            self.answers.push(answer(job));
            return;
        };
        p.clears.push(job);
        let busy = p.busy;
        self.drop_work(id, piece);
        if !busy {
            self.cleared(id, piece);
        }
    }

    /// Turns away everything that waits for a piece.
    fn drop_work(&mut self, id: u64, piece: u32) {
        let Some(p) = self.stores.get_mut(&id).and_then(|s| s.pieces.get_mut(&piece)) else {
            return;
        };
        let blocks = std::mem::take(&mut p.blocks);
        let hash = p.hash.take();
        (p.running, p.hashed, p.doubted) = (None, 0, p.busy);
        self.shrunk(id, blocks.values().map(|b| b.data.len()).sum());
        self.answers.extend(blocks.values().map(|b| aborted(b.job)));
        self.answers.extend(hash.map(|h| aborted(h.job)));
    }

    /// Answers those who asked for the piece to be forgotten, once no worker has it.
    fn cleared(&mut self, id: u64, piece: u32) {
        let Some(store) = self.stores.get_mut(&id) else {
            return;
        };
        if let Some(p) = store.pieces.remove(&piece) {
            self.answers.extend(p.clears.into_iter().map(answer));
        }
    }

    fn stop(&mut self, storage: u32, job: u64) {
        let id = self.open.get(&storage).copied();
        let Some((id, store)) = id.and_then(|id| Some((id, self.stores.get_mut(&id)?))) else {
            self.answers.push(answer(job));
            return;
        };
        store.stops.push(job);
        self.give_up_stuck(id);
        self.settle(id);
    }

    /// Nobody waits for room any longer once the torrent stops.
    fn give_up_stuck(&mut self, id: u64) {
        if self.stores.get(&id).is_some_and(|s| s.stuck.is_some()) {
            self.give_up(id, |p| !p.blocks.is_empty());
            self.loosen(id);
        }
    }

    fn give_up(&mut self, id: u64, which: impl Fn(&Piece) -> bool) {
        let pieces: Vec<u32> = self.stores.get(&id).map_or_default(|s| {
            let those = s.pieces.iter().filter(|(_, p)| which(p));
            those.map(|(piece, _)| *piece).collect()
        });
        for piece in pieces {
            self.drop_work(id, piece);
        }
    }

    /// The disk has room again, or nothing waits for it any more.
    fn loosen(&mut self, id: u64) {
        if let Some(store) = self.stores.get_mut(&id)
            && store.stuck.take().is_some()
        {
            self.queued += store.bytes;
            self.drained = true;
            self.wake_all(id);
        }
    }

    /// Lets a torrent go whose last work is over.
    fn settle(&mut self, id: u64) {
        let Some(store) = self.stores.get_mut(&id) else {
            return;
        };
        if store.stops.is_empty() && !store.closed || store.waiting > 0 || store.running > 0 {
            return;
        }
        if store.pieces.values().any(|p| !p.blocks.is_empty() || p.hash.is_some()) {
            return;
        }
        store.pieces.clear();
        self.rested.push((store.seen.key, store.closed));
        self.answers
            .extend(std::mem::take(&mut store.stops).into_iter().map(answer));
        if store.closed {
            self.stores.remove(&id);
        }
    }

    fn abort(&mut self) {
        self.closing = true;
        let (pieces, jobs): (Vec<_>, Vec<_>) = self.queue.drain(..).partition(|w| w.job().is_none());
        self.queue = pieces.into();
        for work in jobs {
            self.answers.extend(work.job().map(aborted));
            if let Some(store) = self.stores.get_mut(&work.store()) {
                store.waiting -= 1;
            }
        }
        let stores: Vec<u64> = self.stores.keys().copied().collect();
        for id in stores {
            self.give_up(id, |_| true);
            self.loosen(id);
            self.settle(id);
        }
    }

    /// The next work. A torrent leaves one of the workers to the others, as its disk may be slow.
    fn take(&mut self, threads: usize) -> Option<Work> {
        let most = threads.saturating_sub(1).max(1);
        let fits = |w: &Work| self.stores.get(&w.store()).is_none_or(|s| s.running < most);
        let at = self.queue.iter().position(fits)?;
        let work = self.queue.remove(at)?;
        if let Some(store) = self.stores.get_mut(&work.store()) {
            store.waiting -= 1;
            store.running += 1;
        }
        Some(work)
    }

    /// A worker is done with what it took.
    fn over(&mut self, id: u64, most: usize) {
        if let Some(store) = self.stores.get_mut(&id) {
            store.running -= 1;
            // Something may have waited for this torrent to have fewer workers.
            self.woken += 1;
        }
        if self.closing {
            self.woken = usize::MAX;
        }
        self.settle(id);
        if self.owed && self.queued <= most / 2 {
            self.owed = false;
            self.drained = true;
        }
    }

    /// Tries a piece of every stuck torrent whose time has come; how long until the next one.
    fn retry(&mut self, now: Instant) -> Option<Duration> {
        let mut due = Vec::new();
        let mut first: Option<Instant> = None;
        for (id, store) in &mut self.stores {
            let Some(stuck) = &mut store.stuck else {
                continue;
            };
            if stuck.next <= now {
                stuck.next = now + self.again;
                let mut pieces = store.pieces.iter_mut();
                if let Some((piece, p)) = pieces.find(|(_, p)| !p.busy && !p.queued && !p.blocks.is_empty()) {
                    p.queued = true;
                    due.push(Work::Piece {
                        store: *id,
                        piece: *piece,
                    });
                }
            }
            first = Some(first.map_or(stuck.next, |f| f.min(stuck.next)));
        }
        for work in due {
            self.push(work);
        }
        first.map(|at| at.saturating_duration_since(now))
    }

    fn begin(&mut self, id: u64, piece: u32) -> Option<Taken> {
        let store = self.stores.get_mut(&id)?;
        // It may have been forgotten and begun anew while it waited in the queue twice.
        let p = store.pieces.get_mut(&piece).filter(|p| !p.busy)?;
        p.queued = false;
        p.busy = true;
        if std::mem::take(&mut p.doubted) {
            (p.running, p.hashed) = (None, 0);
        }
        Some(Taken {
            seen: store.seen.clone(),
            blocks: p.blocks.iter().map(|(start, b)| (*start, b.clone())).collect(),
            running: p.running.take(),
        })
    }

    /// The blocks a worker took are on the disk.
    fn wrote(&mut self, id: u64, piece: u32, blocks: &[(u32, Block)], running: Option<Running>) {
        let Some(p) = self.stores.get_mut(&id).and_then(|s| s.pieces.get_mut(&piece)) else {
            return;
        };
        p.hashed = running.as_ref().map_or(0, |r| r.next);
        p.running = running;
        let mut bytes = 0;
        for (start, block) in blocks {
            // Another one may be in its place by now, or it was turned away.
            if p.blocks.get(start).is_some_and(|b| b.job == block.job) {
                p.blocks.remove(start);
                bytes += block.data.len();
                self.answers.push(answer(block.job));
            }
        }
        self.shrunk(id, bytes);
        if !blocks.is_empty() {
            self.loosen(id);
        }
    }

    /// What comes after the blocks: the hash to work out, or `None` when the worker is done with the piece.
    fn hash_next(&mut self, id: u64, piece: u32) -> Option<(HashJob, Option<Running>)> {
        let store = self.stores.get_mut(&id)?;
        let p = store.pieces.get_mut(&piece)?;
        if p.clears.is_empty()
            && p.blocks.is_empty()
            && let Some(hash) = p.hash
        {
            if std::mem::take(&mut p.doubted) {
                (p.running, p.hashed) = (None, 0);
            }
            return Some((hash, p.running.take()));
        }
        self.leave(id, piece);
        None
    }

    fn hashed(&mut self, id: u64, piece: u32, hash: HashJob, answer: LtAnswer) {
        if let Some(p) = self.stores.get_mut(&id).and_then(|s| s.pieces.get_mut(&piece)) {
            if p.hash.is_some_and(|h| h.job == hash.job) {
                p.hash = None;
                self.answers.push(answer);
            }
            p.hashed = 0;
        }
        self.leave(id, piece);
    }

    /// The worker lets go of the piece.
    fn leave(&mut self, id: u64, piece: u32) {
        let Some(p) = self.stores.get_mut(&id).and_then(|s| s.pieces.get_mut(&piece)) else {
            return;
        };
        p.busy = false;
        if !p.clears.is_empty() {
            self.drop_work(id, piece);
            self.cleared(id, piece);
        } else if !p.blocks.is_empty() || p.hash.is_some() {
            self.wake(id, piece);
        } else if p.running.is_none()
            && let Some(store) = self.stores.get_mut(&id)
        {
            store.pieces.remove(&piece);
        }
    }

    /// Writing failed. Says what the app should hear of it.
    fn not_written(
        &mut self,
        id: u64,
        piece: u32,
        blocks: &[(u32, Block)],
        error: &FileError,
        now: Instant,
    ) -> Option<StorageNote> {
        let store = self.stores.get_mut(&id)?;
        let note = space_problem(&error.1);
        let held = cfg!(windows) && matches!(error.1.raw_os_error(), Some(32 | 33));
        let limit = if held { LOCKED_FOR } else { self.give_up };
        let expired = store
            .stuck
            .as_ref()
            .is_some_and(|s| now.saturating_duration_since(s.since) >= s.limit);
        if (note.is_some() || held) && !expired {
            if self.closing || store.closed || !store.stops.is_empty() {
                self.give_up(id, |p| !p.blocks.is_empty());
                self.leave(id, piece);
                return None;
            }
            let new = store.stuck.is_none();
            if new {
                store.stuck = Some(Stuck {
                    since: now,
                    next: now + self.again,
                    limit,
                });
                self.queued -= store.bytes;
                // Those told to wait are let go; the torrent's own peers wait again with their next block.
                self.owed = false;
                self.drained = true;
            }
            self.leave(id, piece);
            return note.filter(|_| new);
        }
        let why = told(error);
        let p = store.pieces.get_mut(&piece)?;
        let mut bytes = 0;
        for (start, block) in blocks {
            if p.blocks.get(start).is_some_and(|b| b.job == block.job) {
                p.blocks.remove(start);
                bytes += block.data.len();
                self.answers.push(failed(block.job, why.clone()));
            }
        }
        if let Some(hash) = p.hash.take() {
            self.answers.push(failed(hash.job, why));
        }
        p.hashed = 0;
        self.shrunk(id, bytes);
        self.leave(id, piece);
        None
    }

    /// A worker panicked over it.
    fn broke(&mut self, work: &Work) {
        if let Work::Piece { store, piece } = work {
            self.drop_work(*store, *piece);
            self.leave(*store, *piece);
        } else if let Some(job) = work.job() {
            self.answers.push(failed(job, problem(LtDiskError::Other, 0, 0)));
        }
    }

    /// A block that waits to be written, when exactly that is asked for.
    fn in_memory(&self, id: u64, piece: u32, start: u32, len: u32) -> Option<Vec<u8>> {
        let block = self.stores.get(&id)?.pieces.get(&piece)?.blocks.get(&start)?;
        (block.data.len() == len as usize).then(|| block.data.to_vec())
    }
}

pub(super) struct Shared {
    pub(super) registry: Arc<StorageRegistry>,
    host: OnceLock<Box<dyn Answers>>,
    /// Told each torrent that left, once its last work is over.
    left: mpsc::UnboundedSender<HashKey>,
    expected: Mutex<HashMap<HashKey, Arc<Expected>>>,
    most: usize,
    threads: usize,
    desk: Mutex<Desk>,
    ready: Condvar,
}

impl Shared {
    /// Answers are sent while the desk is still held, so that two workers can't send theirs in the wrong order.
    fn with<T>(&self, work: impl FnOnce(&mut Desk) -> T) -> T {
        let mut desk = lock(&self.desk);
        let out = work(&mut desk);
        self.send(&mut desk);
        out
    }

    fn send(&self, desk: &mut Desk) {
        for (key, left) in std::mem::take(&mut desk.rested) {
            self.registry.close_files(&key);
            if left {
                let _ = self.left.send(key);
            }
        }
        let answers = std::mem::take(&mut desk.answers);
        if let Some(host) = self.host.get() {
            if !answers.is_empty() {
                host.done(answers);
            }
            if std::mem::take(&mut desk.drained) {
                host.drained();
            }
        }
        match std::mem::take(&mut desk.woken) {
            0 => {}
            1 => self.ready.notify_one(),
            _ => self.ready.notify_all(),
        }
    }

    pub(super) fn expected(&self, key: &HashKey) -> Option<Arc<Expected>> {
        lock(&self.expected).get(key).cloned()
    }

    fn seen(&self, id: u64) -> Option<Seen> {
        lock(&self.desk).stores.get(&id).map(|s| s.seen.clone())
    }

    /// Padding reads as zeros.
    pub(super) fn read_span(&self, seen: &Seen, at: u64, buf: &mut [u8]) -> Result<(), FileError> {
        let p = self
            .registry
            .get(&seen.key)
            .ok_or_else(|| (0, io::Error::from(io::ErrorKind::NotFound)))?;
        for (file, offset, range) in seen.spans(at, buf.len()) {
            let part = &mut buf[range];
            if p.paths.get(file as usize).is_none_or(Option::is_none) {
                part.fill(0);
            } else if self.registry.nowhere(&seen.key, &p, file) {
                return Err((file, io::ErrorKind::NotFound.into()));
            } else {
                self.registry
                    .read_at(&seen.key, &p, file, offset, part)
                    .map_err(|e| (file, e))?;
            }
        }
        Ok(())
    }

    fn write_span(&self, seen: &Seen, at: u64, data: &[u8]) -> Result<(), FileError> {
        let p = self
            .registry
            .get(&seen.key)
            .ok_or_else(|| (0, io::Error::other("no longer registered")))?;
        for (file, offset, range) in seen.spans(at, data.len()) {
            if p.paths.get(file as usize).is_none_or(Option::is_none) {
                continue;
            }
            self.fit(seen, file)?;
            self.registry
                .write_at(&seen.key, &p, file, offset, &data[range])
                .map_err(|e| (file, e))?;
        }
        Ok(())
    }

    /// Gives a wanted file its length, once.
    pub(super) fn fit(&self, seen: &Seen, file: u32) -> Result<(), FileError> {
        if lock(&seen.fitted).contains(&file) {
            return Ok(());
        }
        if let (Some(p), Some((_, size))) = (self.registry.get(&seen.key), seen.file(file)) {
            self.registry.fit(&seen.key, &p, file, size).map_err(|e| (file, e))?;
        }
        lock(&seen.fitted).insert(file);
        Ok(())
    }

    fn run(&self, work: &Work) {
        match *work {
            Work::Piece { store, piece } => self.piece(store, piece),
            Work::Read {
                store,
                job,
                piece,
                start,
                len,
            } => {
                let done = self
                    .block(store, piece, start, len)
                    .map(|data| LtAnswer { data, ..answer(job) });
                self.with(|d| d.answers.push(done.unwrap_or_else(|e| failed(job, told(&e)))));
            }
            Work::Hash2 {
                store,
                job,
                piece,
                start,
            } => {
                let len = self
                    .seen(store)
                    .map_or(0, |s| v2_len(&s, piece).saturating_sub(start).min(BLOCK));
                let done = self.block(store, piece, start, len).map(|data| LtAnswer {
                    more: Sha256::digest(&data).to_vec(),
                    ..answer(job)
                });
                self.with(|d| d.answers.push(done.unwrap_or_else(|e| failed(job, told(&e)))));
            }
            Work::Check {
                store,
                job,
                resumed,
                ref have,
            } => {
                let Some(seen) = self.seen(store) else {
                    return self.with(|d| d.answers.push(aborted(job)));
                };
                let (status, problem) = match check::look(self, &seen, resumed, have) {
                    check::Answer::Right => (0, problem(LtDiskError::None, 0, 0)),
                    check::Answer::CheckAll => (1, problem(LtDiskError::None, 0, 0)),
                    check::Answer::Unreachable(e) => (2, told(&e)),
                };
                self.with(|d| {
                    d.answers.push(LtAnswer {
                        problem,
                        status,
                        ..answer(job)
                    });
                });
            }
        }
    }

    fn block(&self, store: u64, piece: u32, start: u32, len: u32) -> Result<Vec<u8>, FileError> {
        if let Some(data) = lock(&self.desk).in_memory(store, piece, start, len) {
            return Ok(data);
        }
        let seen = self.seen(store).filter(|s| s.holds(piece, start, len as usize));
        let seen = seen.ok_or_else(|| (0, io::Error::from(io::ErrorKind::UnexpectedEof)))?;
        let mut data = vec![0; len as usize];
        self.read_span(&seen, seen.start(piece) + u64::from(start), &mut data)?;
        Ok(data)
    }

    fn piece(&self, id: u64, piece: u32) {
        let Some(taken) = self.with(|d| d.begin(id, piece)) else {
            return;
        };
        let Taken {
            seen,
            blocks,
            mut running,
        } = taken;
        if let Err(error) = self.write_blocks(&seen, piece, &blocks) {
            let note = self.with(|d| d.not_written(id, piece, &blocks, &error, Instant::now()));
            if let Some(note) = note {
                self.registry.notes.push(seen.key, note);
            }
            return;
        }
        for (start, block) in &blocks {
            let run = running.get_or_insert_with(|| Running {
                sha: Sha1::new(),
                next: 0,
            });
            if run.next == *start {
                run.sha.update(&block.data);
                run.next += u32::try_from(block.data.len()).unwrap_or(0);
            }
        }
        let next = self.with(|d| {
            d.wrote(id, piece, &blocks, running);
            d.hash_next(id, piece)
        });
        let Some((hash, running)) = next else {
            return;
        };
        let found = match self.digest(&seen, piece, hash, running) {
            Ok((data, more)) => LtAnswer {
                data,
                more,
                ..answer(hash.job)
            },
            Err(e) => failed(hash.job, told(&e)),
        };
        self.with(|d| d.hashed(id, piece, hash, found));
    }

    /// Neighbours go to the disk together.
    fn write_blocks(&self, seen: &Seen, piece: u32, blocks: &[(u32, Block)]) -> Result<(), FileError> {
        let at = seen.start(piece);
        let mut rest = blocks;
        while let Some((start, first)) = rest.first() {
            let mut len = first.data.len();
            let mut count = 1;
            while let Some((next, block)) = rest.get(count)
                && *next as usize == *start as usize + len
                && len + block.data.len() <= MERGED
            {
                len += block.data.len();
                count += 1;
            }
            let (now, later) = rest.split_at(count);
            if count == 1 {
                self.write_span(seen, at + u64::from(*start), &first.data)?;
            } else {
                let parts: Vec<&[u8]> = now.iter().map(|(_, b)| &*b.data).collect();
                self.write_span(seen, at + u64::from(*start), &parts.concat())?;
            }
            rest = later;
        }
        Ok(())
    }

    /// The SHA-1 of a piece, going on from `running`, and the SHA-256 of its first blocks.
    fn digest(
        &self,
        seen: &Seen,
        piece: u32,
        hash: HashJob,
        running: Option<Running>,
    ) -> Result<(Vec<u8>, Vec<u8>), FileError> {
        let (at, len) = (seen.start(piece), seen.piece_len(piece));
        let (mut sha, mut next) = match running.filter(|_| hash.v1 && hash.v2 == 0) {
            Some(r) => (r.sha, r.next),
            None => (Sha1::new(), 0),
        };
        let v2_len = if hash.v2 > 0 { v2_len(seen, piece) } else { 0 };
        let len = if hash.v1 { len } else { v2_len };
        let mut more = Vec::with_capacity(hash.v2 as usize * 32);
        let mut buf = vec![0; len.saturating_sub(next).min(CHUNK) as usize];
        while next < len {
            let part = &mut buf[..(len - next).min(CHUNK) as usize];
            self.read_span(seen, at + u64::from(next), part)?;
            if hash.v1 {
                sha.update(&*part);
            }
            let in_v2 = v2_len.saturating_sub(next).min(CHUNK) as usize;
            for block in part[..in_v2.min(part.len())].chunks(BLOCK as usize) {
                if more.len() < hash.v2 as usize * 32 {
                    more.extend_from_slice(&Sha256::digest(block));
                }
            }
            next += u32::try_from(part.len()).unwrap_or(CHUNK);
        }
        let data = if hash.v1 { sha.finalize().to_vec() } else { Vec::new() };
        Ok((data, more))
    }
}

/// How much of a piece version 2 hashes: a piece never reaches into the next file there.
fn v2_len(seen: &Seen, piece: u32) -> u32 {
    let (at, len) = (seen.start(piece), seen.piece_len(piece));
    let file = seen.spans(at, len as usize).next();
    file.map_or(0, |(_, _, range)| u32::try_from(range.len()).unwrap_or(len))
}

fn work(shared: &Shared) {
    let mut desk = lock(&shared.desk);
    loop {
        if let Some(work) = desk.take(shared.threads) {
            drop(desk);
            if catch_unwind(AssertUnwindSafe(|| shared.run(&work))).is_err() {
                shared.with(|d| d.broke(&work));
            }
            shared.with(|d| d.over(work.store(), shared.most));
            desk = lock(&shared.desk);
            continue;
        }
        if desk.closing && desk.queue.is_empty() && desk.stores.values().all(|s| s.running == 0) {
            return;
        }
        let pause = desk.retry(Instant::now());
        if desk.woken > 0 {
            shared.send(&mut desk);
            continue;
        }
        desk = match pause {
            Some(time) => {
                let waited = shared.ready.wait_timeout(desk, time);
                waited.unwrap_or_else(PoisonError::into_inner).0
            }
            None => shared.ready.wait(desk).unwrap_or_else(PoisonError::into_inner),
        };
    }
}

pub(crate) struct Pool {
    shared: Arc<Shared>,
}

impl Pool {
    /// `most` bytes may wait to be written before peers are asked to wait. `left` is told each torrent that left, once
    /// its last work is over.
    pub(crate) fn start(
        registry: Arc<StorageRegistry>,
        threads: usize,
        most: usize,
        left: mpsc::UnboundedSender<HashKey>,
    ) -> io::Result<Arc<Self>> {
        Self::with_waits(registry, threads, most, left, (RETRY_EVERY, GIVE_UP_AFTER))
    }

    fn with_waits(
        registry: Arc<StorageRegistry>,
        threads: usize,
        most: usize,
        left: mpsc::UnboundedSender<HashKey>,
        (again, give_up): (Duration, Duration),
    ) -> io::Result<Arc<Self>> {
        let threads = threads.max(1);
        let pool = Arc::new(Self {
            shared: Arc::new(Shared {
                registry,
                host: OnceLock::new(),
                left,
                expected: Mutex::default(),
                most,
                threads,
                desk: Mutex::new(Desk::new(again, give_up)),
                ready: Condvar::new(),
            }),
        });
        for _ in 0..threads {
            let shared = Arc::clone(&pool.shared);
            std::thread::Builder::new()
                .name("torrent-disk".into())
                .spawn(move || work(&shared))?;
        }
        Ok(pool)
    }

    pub(crate) fn expect(&self, key: HashKey, what: Expected) {
        lock(&self.shared.expected).insert(key, Arc::new(what));
    }

    pub(crate) fn forget(&self, key: &HashKey) {
        lock(&self.shared.expected).remove(key);
    }

    /// The torrent's files are somewhere else or have other names now.
    pub(crate) fn moved(&self, key: &HashKey) {
        self.shared.registry.close_files(key);
        for store in lock(&self.shared.desk).stores.values().filter(|s| s.seen.key == *key) {
            lock(&store.seen.fitted).clear();
        }
    }

    /// Whether work with the torrent's files may still be going on.
    pub(crate) fn holds(&self, key: &HashKey) -> bool {
        lock(&self.shared.desk).stores.values().any(|s| s.seen.key == *key)
    }

    pub(super) fn answer_to(&self, host: Box<dyn Answers>) {
        let _ = self.shared.host.set(host);
    }
}

impl Drop for Pool {
    /// When no session came to be, nobody else ends the workers.
    fn drop(&mut self) {
        self.shared.with(|d| {
            d.abort();
            d.woken = usize::MAX;
        });
    }
}

/// What libtorrent is given.
pub(crate) struct Served(pub Arc<Pool>);

impl saganak_lt::Disk for Served {
    fn start(&self, host: SharedPtr<DiskHost>) {
        self.0.answer_to(Box::new(host));
    }

    fn open(&self, storage: u32, layout: LtLayout) {
        self.0.shared.with(|d| d.open(storage, layout));
    }

    fn close(&self, storage: u32) {
        self.0.shared.with(|d| d.close(storage));
    }

    fn read(&self, job: u64, storage: u32, piece: u32, start: u32, len: u32) {
        self.0.shared.with(|d| d.read(storage, job, (piece, start, len)));
    }

    fn write(&self, job: u64, storage: u32, piece: u32, start: u32, data: &[u8]) -> bool {
        let most = self.0.shared.most;
        self.0.shared.with(|d| d.write(storage, job, piece, start, data, most))
    }

    fn hash(&self, job: u64, storage: u32, piece: u32, v1: bool, v2: u32) {
        self.0.shared.with(|d| d.hash(storage, piece, HashJob { job, v1, v2 }));
    }

    fn hash2(&self, job: u64, storage: u32, piece: u32, start: u32) {
        let hash = |store| Work::Hash2 {
            store,
            job,
            piece,
            start,
        };
        self.0.shared.with(|d| d.add(storage, job, hash));
    }

    fn check(&self, job: u64, storage: u32, resumed: bool, have: Vec<u8>) {
        let check = |store| Work::Check {
            store,
            job,
            resumed,
            have,
        };
        self.0.shared.with(|d| d.add(storage, job, check));
    }

    fn stop(&self, job: u64, storage: u32) {
        self.0.shared.with(|d| d.stop(storage, job));
    }

    fn clear(&self, job: u64, storage: u32, piece: u32) {
        self.0.shared.with(|d| d.clear(storage, piece, job));
    }

    fn abort(&self) {
        self.0.shared.with(|d| {
            d.abort();
            d.woken = usize::MAX;
        });
    }
}

#[cfg(test)]
mod tests;
