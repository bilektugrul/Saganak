//! The engine actor: owns the libtorrent session and does what the app asks for, one command at a time.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use saganak_domain::torrent::PieceOrder;
use saganak_lt::{LtSession, SharedPtr};
use tokio::time::Instant;

use super::convert::{FIRST, edges, levels, per_second, session_torrent};
use super::disk::Expected;
use super::known::{Ask, Known, Shape, Stage, Turn, Wish};
use super::lookup::Looking;
use super::open::Open;
use super::resume::Memory;
use super::settings::{HURRY, dialling, speed_limits, with_tries};
use crate::TorrentError;
use crate::budget::{PausedBudget, to_release};
use crate::change::{Applied, Change, Terms};
use crate::command::{AddSpec, Command, Reply};
use crate::config::EngineConfig;
use crate::engine::Mailbox;
use crate::lookup::Met;
use crate::meta::ReadLimits;
use crate::snapshot::{Detail, Snapshots};
use crate::status::HashKey;
use crate::storage::{TorrentPlacement, name_in_use};

const TICK: Duration = Duration::from_millis(500);
const NETWORK_TICKS: u64 = 10;
const ADDS_WITHIN: Duration = Duration::from_secs(30);
const PAUSES_WITHIN: Duration = Duration::from_secs(10);
const SAVES_WITHIN: Duration = Duration::from_secs(5);
/// The app moves or deletes the files right afterwards, so a slow disk gets its time.
const LEAVES_WITHIN: Duration = Duration::from_secs(30);
const SAVED_EVERY: Duration = Duration::from_secs(30);
const SAVED_AT_ONCE: usize = 4;
/// How many of a torrent's files are looked for to tell whether there is anything to check.
const LOOKED_FOR: usize = 1000;

pub(crate) struct Actor {
    pub(super) mail: Mailbox,
    pub(super) config: EngineConfig,
    pub(super) open: Option<Open>,
    pub(super) identity: [u8; 20],
    pub(super) torrents: HashMap<HashKey, Known>,
    pub(super) by_id: HashMap<u32, HashKey>,
    last_id: u32,
    pub(super) lookups: Vec<Looking>,
    pub(super) met: Met,
    /// Down and up for all torrents together, in bytes per second; 0 is no limit.
    pub(super) limits: (u64, u64),
    /// Until when connections are made in a hurry, for a torrent that just started.
    pub(super) hurry: Option<Instant>,
    tick: u64,
    budget: PausedBudget,
    pub(super) idle_since: Option<Instant>,
    /// The app is closing, so nothing starts the engine again.
    pub(super) stopped: bool,
}

async fn sleep_until(deadline: Option<Instant>) {
    if let Some(at) = deadline {
        tokio::time::sleep_until(at).await;
    }
}

async fn rung(bell: Option<Arc<tokio::sync::Notify>>) {
    if let Some(bell) = bell {
        bell.notified().await;
    }
}

/// Whether the disk has something of a torrent nothing is remembered of.
fn something_there(p: &TorrentPlacement, wanted: &[u8]) -> bool {
    let files = (0_u32..).zip(wanted).filter(|(_, level)| **level > 0).map(|(i, _)| i);
    files.take(LOOKED_FOR).any(|file| {
        let name = name_in_use(p, file);
        name.is_some_and(|n| p.backend.len_and_modified(&n).is_ok_and(|(len, _)| len > 0))
    })
}

impl Actor {
    pub(crate) fn new(mail: Mailbox) -> Self {
        Self {
            config: mail.config.clone(),
            mail,
            open: None,
            identity: [0; 20],
            torrents: HashMap::new(),
            by_id: HashMap::new(),
            last_id: 0,
            lookups: Vec::new(),
            met: Met::default(),
            limits: (0, 0),
            hurry: None,
            tick: 0,
            budget: PausedBudget::default(),
            idle_since: None,
            stopped: false,
        }
    }

    pub(crate) async fn run(mut self) {
        let mut next_tick = Instant::now() + TICK;
        loop {
            self.apply_pauses().await;
            if self.mail.leases.held() > 0 {
                self.start_if_needed().await;
            }
            let deadline = self.idle_deadline();
            let bell = self.open.as_ref().map(|o| Arc::clone(&o.bell));
            let rings = bell.is_some();
            let ticking = rings && !(self.torrents.is_empty() && self.lookups.is_empty());
            tokio::select! {
                biased;
                () = self.mail.pauses.wake.notified() => {}
                () = self.mail.leases.changed.notified() => self.leases_changed(),
                command = self.mail.rx.recv() => match command {
                    Some(command) => self.handle(command).await,
                    None => break,
                },
                () = tokio::time::sleep_until(next_tick), if ticking => {
                    next_tick = Instant::now() + TICK;
                    self.ask_round();
                }
                () = rung(bell), if rings => self.drain(),
                () = sleep_until(deadline), if deadline.is_some() => self.stop().await,
            }
        }
        self.stop().await;
    }

    fn idle_deadline(&self) -> Option<Instant> {
        let since = self.idle_since?;
        (self.open.is_some() && self.config.idle != Duration::MAX).then(|| since + self.config.idle)
    }

    fn leases_changed(&mut self) {
        if self.mail.leases.held() == 0 {
            self.idle_since.get_or_insert_with(Instant::now);
        } else {
            self.idle_since = None;
            if self.open.is_none() {
                self.mail.status.send_modify(|s| s.start_error = None);
            }
        }
    }

    /// Reads what the session says until `done` holds; `false` when it still doesn't after `most`.
    pub(super) async fn until(&mut self, most: Duration, done: impl Fn(&Self) -> bool) -> bool {
        let end = Instant::now() + most;
        loop {
            self.drain();
            if done(self) {
                return true;
            }
            let Some(open) = &mut self.open else { return false };
            let now = Instant::now();
            if now >= end {
                return false;
            }
            let bell = Arc::clone(&open.bell);
            tokio::select! {
                () = bell.notified() => {}
                _ = open.left.recv() => {}
                () = tokio::time::sleep_until(end.min(now + TICK)) => {}
            }
        }
    }

    pub(super) fn lt(&self) -> Result<SharedPtr<LtSession>, TorrentError> {
        self.open.as_ref().map(|o| o.lt.clone()).ok_or(TorrentError::NotLoaded)
    }

    pub(super) fn memory(&self) -> Memory {
        Memory::new(&self.config.data_dir)
    }

    pub(super) fn new_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    async fn handle(&mut self, command: Command) {
        match command {
            Command::SetSessionLimits { down, up } => {
                self.limits = (down, up);
                if let Ok(lt) = self.lt() {
                    let _ = lt.apply(&speed_limits(&self.config, self.limits));
                }
            }
            Command::Reconfigure(config, reply) => {
                let done = self.reconfigure(*config).await;
                let _ = reply.send(Ok(done));
            }
            Command::Stop(reply) => {
                self.stopped = true;
                self.stop().await;
                let _ = reply.send(Ok(()));
            }
            Command::Add(spec, reply) => {
                let result = self.add(*spec).await;
                self.finish(reply, result);
            }
            Command::Pause(key, reply) => {
                let result = self.pause(key).await;
                self.finish(reply, result);
            }
            Command::Resume(key, reply) => {
                let result = self.resume(key).await;
                self.finish(reply, result);
            }
            Command::Release(key, reply) => {
                let result = self.release(key).await;
                self.finish(reply, result);
            }
            Command::Remove(key, reply) => {
                let result = self.remove(key).await;
                let _ = self.memory().forget(&key);
                self.finish(reply, result);
            }
            Command::Recheck(key, reply) => {
                let result = self.recheck(key).await;
                self.finish(reply, result);
            }
            Command::SetFiles {
                key,
                wanted,
                priorities,
                reply,
            } => {
                let result = self.set_files(key, &wanted, &priorities).await;
                let _ = reply.send(result);
            }
            Command::ReopenSockets => self.refresh_sockets().await,
            Command::Lookup {
                request,
                magnet,
                progress,
                reply,
            } => self.lookup(request, *magnet, progress, reply).await,
            other => self.handle_at_once(other),
        }
    }

    /// The commands that need no answer from the session first.
    fn handle_at_once(&mut self, command: Command) {
        match command {
            Command::Reannounce(key, reply) => {
                let _ = reply.send(self.reannounce(key));
            }
            Command::Pieces(key, reply) => self.ask(
                key,
                Ask::Pieces {
                    reply,
                    map: None,
                    arriving: None,
                },
            ),
            Command::Peers(key, reply) => self.ask(key, Ask::Peers(reply)),
            Command::Availability(key, reply) => self.ask(key, Ask::Availability(reply)),
            Command::Apply { key, changes, reply } => {
                let _ = reply.send(self.change(key, changes));
            }
            Command::SetOrder { key, order, reply } => {
                let _ = reply.send(self.set_order(key, order));
            }
            Command::AddPeers { key, peers, private } => {
                if let Some(known) = self.torrents.get_mut(&key) {
                    known.keep_named(&peers);
                }
                let lookup = self.lookups.iter().find(|l| l.key == key).map(|l| l.id);
                if let Some(id) = self.torrents.get(&key).map(|k| k.id).or(lookup) {
                    self.connect(id, &peers, private);
                }
            }
            Command::CancelLookup { request } => self.cancel_lookup(request),
            Command::Watch { key, detail } => self.watch(key, detail),
            _ => {}
        }
    }

    fn finish<T>(&mut self, reply: Reply<T>, result: Result<T, TorrentError>) {
        self.publish();
        let _ = reply.send(result);
    }

    async fn add(&mut self, spec: AddSpec) -> Result<(), TorrentError> {
        if spec.wanted.is_empty() {
            return Err(TorrentError::NothingSelected);
        }
        self.start_if_needed().await;
        if self.open.is_none() {
            let why = self.mail.status.borrow().start_error.clone();
            return Err(TorrentError::Engine(format!("the engine didn't start: {why:?}")));
        }
        let AddSpec {
            key,
            bytes,
            mut placement,
            wanted,
            priorities,
            order,
            paused,
            peers,
            down_bps,
            up_bps,
            peer_limit,
        } = spec;
        // A magnet's lookup would stand in its way.
        self.looked(key, &Ok(Arc::clone(&bytes)));
        if self.torrents.get(&key).is_some_and(Known::failed) {
            self.release(key).await?;
        }
        let mut here = self.torrents.contains_key(&key);
        if let Some(old) = here.then(|| self.mail.registry.get(&key)).flatten() {
            placement.follow(&old);
        }
        placement
            .wanted
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .clone_from(&wanted);
        let torn = self.mail.registry.torn(&key, &placement, &wanted);
        if torn && self.torrents.get(&key).is_some_and(Known::to_be_checked) {
            // That check may have passed what moves now.
            self.release(key).await?;
            here = false;
        }
        if torn {
            self.memory().forget(&key)?;
        }
        if here {
            // What comes in meanwhile still follows the old placement.
            self.mail.registry.select(&key, &wanted)?;
        }
        self.mail.registry.gather(&key, &placement, &wanted)?;
        let wish = Wish {
            terms: Terms {
                bytes,
                peers,
                down_bps,
                up_bps,
                peer_limit,
            },
            levels: levels(placement.paths.len(), &wanted, &priorities),
            order,
            paused,
        };
        self.mail.registry.register(key, placement);
        if here {
            self.renew(key, wish).await?;
            return if torn { self.recheck(key).await } else { Ok(()) };
        }
        let entered = self.enter(key, wish).await;
        if entered.is_err() {
            self.mail.registry.unregister(&key);
        }
        entered
    }

    /// Adds a torrent whose files are registered to the session.
    async fn enter(&mut self, key: HashKey, wish: Wish) -> Result<(), TorrentError> {
        let lt = self.lt()?;
        let meta = crate::meta::read(&wish.terms.bytes, &ReadLimits::KNOWN)?;
        let hashes = crate::sample::piece_hashes(&wish.terms.bytes)?.to_vec();
        let shape = Arc::new(Shape {
            sizes: meta.files.iter().map(|f| f.size).collect(),
            total: meta.total,
            pieces: meta.pieces,
            piece_len: meta.piece_length,
            private: meta.private,
        });
        let memory = self.memory();
        let remembered = memory.read(&key, shape.pieces);
        let placement = self.mail.registry.get(&key).ok_or(TorrentError::NotLoaded)?;
        let reads_all = remembered.have.is_empty() && something_there(&placement, &wish.levels);
        let waits = reads_all && self.checks_enough();
        if let Some(open) = &self.open {
            let expected = Expected {
                hashes,
                doubted_since: self.config.doubted.then(|| memory.written_at(&key)).flatten(),
            };
            open.pool.expect(key, expected);
        }
        let id = self.new_id();
        let places = with_tries(self.places(&wish.terms), self.config.android);
        let add = session_torrent(id, &wish, &shape, remembered, waits, places);
        let mut known = Known::new(id, wish, shape, self.tick, places);
        known.reads_all = reads_all;
        if waits {
            known.turn = Turn::Go;
        }
        self.by_id.insert(id, key);
        self.torrents.insert(key, known);
        let asked = lt.add(&add).map_err(TorrentError::from);
        drop(add);
        if asked.is_ok() {
            let answered = |a: &Self| a.torrents.get(&key).is_none_or(|k| k.stage != Stage::Adding);
            self.until(ADDS_WITHIN, answered).await;
        }
        let refused = match self.torrents.get_mut(&key) {
            None => Some("it left at once".to_owned()),
            Some(known) => match known.stage {
                Stage::Adding => Some("the engine doesn't answer".to_owned()),
                Stage::Refused => Some(known.trouble.take().unwrap_or_default()),
                _ => None,
            },
        };
        if asked.is_err() || refused.is_some() {
            self.forget(key);
            asked?;
            return Err(TorrentError::Engine(refused.unwrap_or_default()));
        }
        self.greet(key, id);
        Ok(())
    }

    /// The first things a new torrent is told.
    fn greet(&self, key: HashKey, id: u32) {
        let Some(known) = self.torrents.get(&key) else { return };
        let mut peers = known.terms.peers.clone();
        peers.extend(self.met.take(&key));
        self.connect(id, &peers, true);
        self.ask_edges(id);
    }

    /// Helps a torrent that starts now to its first peers.
    pub(super) fn hurry(&mut self) {
        if self.hurry.replace(Instant::now() + HURRY).is_none() {
            self.dial();
        }
    }

    fn dial(&self) {
        if let Ok(lt) = self.lt() {
            let _ = lt.apply(&dialling(&self.config, self.hurry.is_some()));
        }
    }

    /// How many peers the torrent may have.
    fn places(&self, terms: &Terms) -> i32 {
        i32::from(if terms.peer_limit == 0 {
            self.config.peer_limit
        } else {
            terms.peer_limit
        })
    }

    /// Changes a torrent in the session to what it is added with now.
    async fn renew(&mut self, key: HashKey, wish: Wish) -> Result<(), TorrentError> {
        self.tell_moved(key);
        let Wish {
            terms,
            levels,
            order,
            paused,
        } = wish;
        self.set_levels(key, levels)?;
        self.set_order(key, order)?;
        self.change(
            key,
            vec![
                Change::Limits {
                    down: terms.down_bps,
                    up: terms.up_bps,
                },
                Change::PeerLimit(terms.peer_limit),
                Change::AddPeers(terms.peers),
            ],
        )?;
        let is_paused = self.torrents.get(&key).is_some_and(|k| k.paused_at.is_some());
        match (is_paused, paused) {
            (false, true) => self.pause(key).await,
            (true, false) => self.resume(key).await,
            _ => Ok(()),
        }
    }

    /// The files are to be looked for anew.
    fn tell_moved(&self, key: HashKey) {
        if let Some(open) = &self.open {
            open.pool.moved(&key);
        }
    }

    fn change(&mut self, key: HashKey, changes: Vec<Change>) -> Result<Applied, TorrentError> {
        let lt = self.lt()?;
        let known = self.torrents.get_mut(&key).ok_or(TorrentError::NotLoaded)?;
        let before = known.terms.clone();
        for change in changes {
            known.terms.take(change);
        }
        let (id, now) = (known.id, known.terms.clone());
        if now == before {
            return Ok(Applied::Unchanged);
        }
        if (now.down_bps, now.up_bps) != (before.down_bps, before.up_bps) {
            lt.set_limits(id, per_second(now.down_bps), per_second(now.up_bps))?;
        }
        let new: Vec<_> = now.peers.into_iter().filter(|p| !before.peers.contains(p)).collect();
        self.connect(id, &new, true);
        Ok(Applied::Live)
    }

    async fn set_files(&mut self, key: HashKey, wanted: &BTreeSet<u32>, priorities: &[u8]) -> Result<(), TorrentError> {
        if wanted.is_empty() {
            return Err(TorrentError::NothingSelected);
        }
        let known = self.torrents.get(&key).ok_or(TorrentError::NotLoaded)?;
        let levels = levels(known.levels.len(), wanted, priorities);
        let registry = &self.mail.registry;
        let torn = registry.get(&key).is_some_and(|p| registry.torn(&key, &p, wanted));
        registry.select(&key, wanted)?;
        // Those selected now get their length with the first block.
        self.tell_moved(key);
        self.set_levels(key, levels)?;
        if !torn {
            return Ok(());
        }
        if self.torrents.get(&key).is_some_and(Known::to_be_checked) {
            // That check may have passed what moved now.
            self.memory().forget(&key)?;
            return self.add_again(key).await;
        }
        self.recheck(key).await
    }

    fn set_levels(&mut self, key: HashKey, levels: Vec<u8>) -> Result<(), TorrentError> {
        let lt = self.lt()?;
        let known = self.torrents.get_mut(&key).ok_or(TorrentError::NotLoaded)?;
        if known.levels != levels {
            lt.set_priorities(known.id, &levels)?;
            known.levels = levels;
            known.reconciled = None;
        }
        Ok(())
    }

    fn set_order(&mut self, key: HashKey, order: PieceOrder) -> Result<(), TorrentError> {
        let lt = self.lt()?;
        let known = self.torrents.get_mut(&key).ok_or(TorrentError::NotLoaded)?;
        if known.order == order {
            return Ok(());
        }
        known.order = order;
        lt.set_sequential(known.id, order != PieceOrder::Default)?;
        // The pieces take their files' priorities again; `PrioritiesSet` raises the first and last ones if they are to be.
        lt.set_priorities(known.id, &known.levels)?;
        Ok(())
    }

    /// A file's priority takes the place of its pieces', so this comes after every change of those.
    pub(super) fn ask_edges(&self, id: u32) {
        let known = self.by_id.get(&id).and_then(|key| self.torrents.get(key));
        if let (Some(known), Ok(lt)) = (known, self.lt())
            && known.order == (PieceOrder::Sequential { first_last: true })
        {
            let _ = lt.set_piece_priorities(id, &edges(&known.shape, &known.levels), FIRST);
        }
    }

    async fn pause(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let lt = self.lt()?;
        let tick = self.tick;
        let known = self.torrents.get_mut(&key).ok_or(TorrentError::NotLoaded)?;
        known.paused_at.get_or_insert(tick);
        if known.turn == Turn::Go {
            known.turn = Turn::None;
            known.stage = Stage::Paused;
        } else if known.failed() {
            known.stage = Stage::Paused;
        } else if known.stage == Stage::Running {
            self.rest(key, &lt).await?;
        }
        self.save(key).await;
        let paused: Vec<_> = self
            .torrents
            .iter()
            .filter_map(|(k, t)| {
                let files = u32::try_from(t.shape.sizes.len()).unwrap_or(u32::MAX);
                t.paused_at.map(|at| (*k, at, files))
            })
            .collect();
        for old in to_release(&paused, &self.budget) {
            let _ = self.release(old).await;
        }
        Ok(())
    }

    /// Stops a running torrent and waits until its last block is on the disk.
    async fn rest(&mut self, key: HashKey, lt: &LtSession) -> Result<(), TorrentError> {
        let known = self.torrents.get_mut(&key).ok_or(TorrentError::NotLoaded)?;
        lt.pause_torrent(known.id)?;
        // What had come is told before the pause is.
        lt.post_updates()?;
        known.stage = Stage::Pausing;
        // Pieces may have come since libtorrent was last asked.
        known.dirty = true;
        let rests = |a: &Self| a.torrents.get(&key).is_none_or(|k| k.stage != Stage::Pausing);
        self.until(PAUSES_WITHIN, rests).await;
        Ok(())
    }

    async fn resume(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let lt = self.lt()?;
        let enough = self.checks_enough();
        let known = self.torrents.get_mut(&key).ok_or(TorrentError::NotLoaded)?;
        known.paused_at = None;
        if known.failed() {
            return self.add_again(key).await;
        }
        lt.set_stop_when_ready(known.id, false)?;
        if known.turn != Turn::None {
            return Ok(());
        }
        if !known.checked && known.reads_all && known.stage == Stage::Paused && enough {
            known.turn = Turn::Go;
            return Ok(());
        }
        lt.resume_torrent(known.id)?;
        // Seen at zero, the counts that begin anew can't be taken for the old ones.
        lt.post_updates()?;
        known.stage = Stage::Running;
        if known.checked {
            self.hurry();
        }
        Ok(())
    }

    /// Takes the torrent out of the session and puts it back as it was.
    async fn add_again(&mut self, key: HashKey) -> Result<(), TorrentError> {
        self.save(key).await;
        let detail = self.torrents.get(&key).map(|k| k.detail);
        let Some(known) = self.take_out(key).await? else {
            return Err(TorrentError::NotLoaded);
        };
        let wish = Wish {
            terms: known.terms,
            levels: known.levels,
            order: known.order,
            paused: known.paused_at.is_some(),
        };
        let entered = self.enter(key, wish).await;
        if entered.is_err() {
            self.mail.registry.unregister(&key);
        }
        if let (Some(known), Some(detail)) = (self.torrents.get_mut(&key), detail) {
            known.detail = detail;
        }
        entered
    }

    async fn release(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let lt = self.lt()?;
        let runs = |k: &Known| k.stage == Stage::Running && k.turn != Turn::Go && !k.failed();
        if self.torrents.get(&key).is_some_and(runs) {
            self.rest(key, &lt).await?;
        }
        self.save(key).await;
        self.remove(key).await
    }

    async fn remove(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let left = self.take_out(key).await;
        self.mail.registry.unregister(&key);
        left.map(drop)
    }

    /// Returns once nobody touches its files any more.
    async fn take_out(&mut self, key: HashKey) -> Result<Option<Known>, TorrentError> {
        let Some(known) = self.forget(key) else {
            return Ok(None);
        };
        self.lt()?.remove(known.id)?;
        let gone = |a: &Self| a.open.as_ref().is_none_or(|o| !o.pool.holds(&key));
        if self.until(LEAVES_WITHIN, gone).await {
            Ok(Some(known))
        } else {
            Err(TorrentError::Engine("the disk didn't finish in time".into()))
        }
    }

    fn forget(&mut self, key: HashKey) -> Option<Known> {
        let mut known = self.torrents.remove(&key)?;
        known.dismiss();
        self.by_id.remove(&known.id);
        if let Some(open) = &self.open {
            open.pool.forget(&key);
        }
        Some(known)
    }

    async fn recheck(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let enough = self.checks_enough();
        let known = self.torrents.get_mut(&key).ok_or(TorrentError::NotLoaded)?;
        if known.to_be_checked() {
            return Ok(());
        }
        let failed = known.failed();
        known.counts.restart();
        (known.checked, known.dirty, known.reads_all) = (false, false, true);
        known.reconciled = None;
        self.memory().forget(&key)?;
        if failed {
            return self.add_again(key).await;
        }
        if enough {
            self.wait_to_recheck(key);
            return Ok(());
        }
        self.start_recheck(key)
    }

    fn wait_to_recheck(&mut self, key: HashKey) {
        if let Some(known) = self.torrents.get_mut(&key) {
            known.turn = Turn::Recheck;
        }
    }

    fn start_recheck(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let lt = self.lt()?;
        let known = self.torrents.get_mut(&key).ok_or(TorrentError::NotLoaded)?;
        known.turn = Turn::None;
        lt.recheck(known.id)?;
        // In this order: a torrent that isn't being checked would stop at once.
        lt.set_stop_when_ready(known.id, known.paused_at.is_some())?;
        if known.stage != Stage::Running {
            lt.resume_torrent(known.id)?;
            known.stage = Stage::Running;
        }
        Ok(())
    }

    fn checks_enough(&self) -> bool {
        let checking = self.torrents.values().filter(|k| k.is_checking()).count();
        checking >= usize::from(self.config.max_checking)
    }

    /// Lets those that wait for a check have theirs, the oldest first.
    pub(super) fn let_check(&mut self) {
        while !self.checks_enough() {
            let waiting = self.torrents.iter();
            let waiting = waiting.filter(|(_, k)| k.turn != Turn::None && k.stage != Stage::Adding);
            let Some((key, turn)) = waiting.min_by_key(|(_, k)| k.id).map(|(key, k)| (*key, k.turn)) else {
                return;
            };
            if turn == Turn::Recheck {
                if self.start_recheck(key).is_err() {
                    return;
                }
                continue;
            }
            let lt = self.lt();
            if let (Some(known), Ok(lt)) = (self.torrents.get_mut(&key), lt) {
                (known.turn, known.stage) = (Turn::None, Stage::Running);
                let _ = lt.resume_torrent(known.id);
            } else {
                return;
            }
        }
    }

    fn reannounce(&self, key: HashKey) -> Result<bool, TorrentError> {
        let known = self.torrents.get(&key).ok_or(TorrentError::NotLoaded)?;
        let runs = known.stage == Stage::Running && known.checked;
        if runs && !known.shape.private {
            self.lt()?.dht_announce(known.id)?;
        }
        Ok(runs)
    }

    fn ask(&mut self, key: HashKey, ask: Ask) {
        let (Some(known), Some(open)) = (self.torrents.get_mut(&key), &self.open) else {
            ask.dismiss();
            return;
        };
        let asked = match &ask {
            Ask::Pieces { .. } => open.lt.post_map(known.id).and_then(|()| open.lt.post_parts(known.id)),
            Ask::Peers(_) => open.lt.post_peers(known.id),
            Ask::Availability(_) => open.lt.post_availability(known.id),
        };
        if asked.is_ok() {
            known.asks.push(ask);
        } else {
            ask.dismiss();
        }
    }

    fn watch(&mut self, key: HashKey, detail: Detail) {
        let (Some(known), Some(open)) = (self.torrents.get_mut(&key), &self.open) else {
            return;
        };
        known.detail = detail;
        match detail {
            Detail::List => {}
            Detail::Files => known.ask_files(&open.lt),
            Detail::Pieces => drop(open.lt.post_map(known.id)),
        }
    }

    /// Has the map of its pieces written, unless it isn't known or nothing changed.
    async fn save(&mut self, key: HashKey) {
        let Ok(lt) = self.lt() else { return };
        let Some(known) = self.torrents.get_mut(&key) else {
            return;
        };
        if known.checked && known.dirty && lt.save_resume(known.id, false, false).is_ok() {
            known.saving = true;
            let saved = |a: &Self| a.torrents.get(&key).is_none_or(|k| !k.saving);
            self.until(SAVES_WITHIN, saved).await;
        }
    }

    /// Asks for everything the next snapshot is made of; it is made when the answers come.
    fn ask_round(&mut self) {
        self.tick += 1;
        if self.hurry.take_if(|until| *until <= Instant::now()).is_some() {
            self.dial();
        }
        let Ok(lt) = self.lt() else { return };
        let _ = lt.post_updates();
        if self.tick.is_multiple_of(NETWORK_TICKS) || self.tick == 1 {
            let _ = lt.post_stats();
        }
        let mut saves = SAVED_AT_ONCE;
        for known in self.torrents.values_mut().filter(|k| k.checked) {
            let runs = known.stage == Stage::Running;
            if runs && !known.state.finished && self.tick.is_multiple_of(2) {
                let _ = lt.post_parts(known.id);
            }
            if known.detail == Detail::Files && runs && self.tick.is_multiple_of(2) {
                known.ask_files(&lt);
            }
            let buckets = known.buckets.as_ref().map(|(pieces, _)| *pieces);
            if known.detail == Detail::Pieces && buckets != Some(known.state.pieces) {
                let _ = lt.post_map(known.id);
            }
            let due = known.dirty && !known.saving && known.saved_at.elapsed() >= SAVED_EVERY;
            if due && saves > 0 && lt.save_resume(known.id, false, true).is_ok() {
                known.saving = true;
                saves -= 1;
            }
        }
        self.tick_lookups();
        self.let_check();
    }

    pub(super) fn publish(&mut self) {
        let old = self.mail.snapshots.borrow().clone();
        let mut next = Snapshots::with_capacity(self.torrents.len());
        for (key, known) in &mut self.torrents {
            next.insert(*key, super::snapshot::of(known, old.get(key)));
        }
        self.mail.snapshots.send_replace(Arc::new(next));
    }

    async fn apply_pauses(&mut self) {
        let keys = self.mail.pauses.take();
        if keys.is_empty() || self.open.is_none() {
            return;
        }
        for key in keys {
            let _ = self.pause(key).await;
        }
        self.publish();
    }
}
