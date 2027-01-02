//! The engine actor: owns the librqbit session on the engine's own runtime and starts and stops it as needed.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use librqbit::api::TorrentIdOrHash;
use librqbit::limits::LimitsConfig;
use librqbit::storage::{BoxStorageFactory, StorageFactoryExt as _};
use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, ManagedTorrentState, Session};
use saganak_domain::torrent::RelPath;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::TorrentError;
use crate::arriving::{add_to_files, arriving};
use crate::budget::{PausedBudget, to_release};
use crate::command::{AddSpec, Command, Reconfigured};
use crate::config::{ConfigChange, EngineConfig, classify};
use crate::counted::{Counted, Fetched};
use crate::details::PeerMarks;
use crate::lease::{Lease, LeaseKind, Leases};
use crate::limits::limit;
use crate::lookup::Met;
use crate::pauses::PendingPauses;
use crate::readd::{Terms, Waiting};
use crate::snapshot::{BUCKETS, Detail, EngineTorrentState, PeerCounts, Snapshots, TorrentSnapshot};
use crate::status::{EngineEvent, EngineStatus, HashKey, StartError};
use crate::storage::{SaganakStorageFactory, StorageRegistry};

#[derive(Clone)]
pub struct EngineHandle {
    tx: mpsc::Sender<Command>,
    pauses: Arc<PendingPauses>,
    leases: Arc<Leases>,
    status: watch::Receiver<EngineStatus>,
    events: broadcast::Sender<EngineEvent>,
    snapshots: watch::Receiver<Arc<Snapshots>>,
    pub registry: Arc<StorageRegistry>,
}

impl EngineHandle {
    /// Starts the actor on a thread and runtime of its own; the engine itself starts with the first lease.
    pub fn spawn(config: EngineConfig, registry: Arc<StorageRegistry>) -> Self {
        let (tx, rx) = mpsc::channel(64);
        let pauses = Arc::new(PendingPauses::default());
        let leases = Arc::new(Leases::default());
        let (status_tx, status) = watch::channel(EngineStatus::default());
        let (events, _) = broadcast::channel(256);
        let (snapshots_tx, snapshots) = watch::channel(Arc::new(Snapshots::new()));
        let actor = Actor {
            config,
            pending: None,
            factory: SaganakStorageFactory(Arc::clone(&registry)).boxed(),
            registry: Arc::clone(&registry),
            torrents: HashMap::new(),
            snapshots: snapshots_tx,
            tick: 0,
            budget: PausedBudget::default(),
            lookups: HashMap::new(),
            met: Arc::default(),
            stopped: false,
            session: None,
            rx,
            pauses: Arc::clone(&pauses),
            leases: Arc::clone(&leases),
            status: status_tx,
            events: events.clone(),
            idle_since: None,
            limits: LimitsConfig::default(),
        };
        let workers = actor.config.workers.max(1);
        let spawned = std::thread::Builder::new()
            .name("torrent-engine".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(workers)
                    .thread_name("torrent")
                    .enable_all()
                    .build();
                if let Ok(runtime) = runtime {
                    runtime.block_on(actor.run());
                }
            });
        drop(spawned);
        Self {
            tx,
            pauses,
            leases,
            status,
            events,
            snapshots,
            registry,
        }
    }

    pub fn snapshots(&self) -> watch::Receiver<Arc<Snapshots>> {
        self.snapshots.clone()
    }

    /// # Errors
    /// The engine is gone, or the command failed.
    pub async fn call<T>(
        &self,
        make: impl FnOnce(oneshot::Sender<Result<T, TorrentError>>) -> Command,
    ) -> Result<T, TorrentError> {
        let (reply, answer) = oneshot::channel();
        self.tx.send(make(reply)).await.map_err(|_| TorrentError::Cancelled)?;
        answer.await.map_err(|_| TorrentError::Cancelled)?
    }

    /// For commands without an answer.
    pub async fn send(&self, command: Command) {
        let _ = self.tx.send(command).await;
    }

    /// Never waits and is never lost, so it is safe from `Drop`.
    pub fn pause_now(&self, key: HashKey) {
        self.pauses.push(key);
    }

    pub fn lease(&self, why: LeaseKind) -> Lease {
        Lease::new(why, Arc::clone(&self.leases))
    }

    pub fn status(&self) -> watch::Receiver<EngineStatus> {
        self.status.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.events.subscribe()
    }
}

pub(crate) struct Actor {
    pub(crate) config: EngineConfig,
    /// A change that waits for the engine to be idle.
    pending: Option<EngineConfig>,
    factory: BoxStorageFactory,
    pub(crate) session: Option<Arc<Session>>,
    rx: mpsc::Receiver<Command>,
    pauses: Arc<PendingPauses>,
    leases: Arc<Leases>,
    status: watch::Sender<EngineStatus>,
    events: broadcast::Sender<EngineEvent>,
    idle_since: Option<Instant>,
    limits: LimitsConfig,
    pub(crate) registry: Arc<StorageRegistry>,
    pub(crate) torrents: HashMap<HashKey, Known>,
    snapshots: watch::Sender<Arc<Snapshots>>,
    pub(crate) tick: u64,
    budget: PausedBudget,
    lookups: HashMap<u64, tokio::task::AbortHandle>,
    met: Arc<Met>,
    /// The app is closing; leases still held don't bring the session back.
    stopped: bool,
}

/// What the actor remembers of a torrent in the session.
pub(crate) struct Known {
    files: u32,
    total: u64,
    pub(crate) paused_at: Option<u64>,
    pub(crate) terms: Terms,
    pub(crate) waiting: Waiting,
    /// Until then a short check after coming back isn't shown.
    pub(crate) settling: Option<Instant>,
    /// Why it couldn't come back into the session.
    pub(crate) failed: Option<String>,
    detail: Detail,
    pub(crate) pieces_done: u64,
    pub(crate) counted: Counted,
    pub(crate) announced_at: Option<Instant>,
    pub(crate) peer_marks: PeerMarks,
    buckets: Option<Arc<[u8]>>,
    sizes: Arc<[u64]>,
    /// The wanted files asked for now; `None` for all.
    pub(crate) open: Option<BTreeSet<u32>>,
}

pub(crate) fn has_failed(handle: &ManagedTorrent) -> bool {
    handle.with_state(|s| matches!(s, ManagedTorrentState::Error(_)))
}

pub(crate) fn id(key: HashKey) -> TorrentIdOrHash {
    TorrentIdOrHash::Hash(librqbit::dht::Id20::new(key))
}

impl Actor {
    async fn run(mut self) {
        let mut next_tick = Instant::now() + TICK;
        loop {
            self.apply_pauses().await;
            if self.session.is_none() && self.leases.held() > 0 && self.status.borrow().start_error.is_none() {
                self.start().await;
            }
            let deadline = self.idle_deadline();
            let readd = self.next_readd();
            let ticking = self.session.is_some() && !self.torrents.is_empty();
            tokio::select! {
                biased;
                () = self.pauses.wake.notified() => {}
                () = self.leases.changed.notified() => self.leases_changed(),
                command = self.rx.recv() => match command {
                    Some(command) => self.handle(command).await,
                    None => break,
                },
                () = sleep_until(readd), if readd.is_some() => self.apply_changes().await,
                () = tokio::time::sleep_until(next_tick), if ticking => {
                    next_tick = Instant::now() + TICK;
                    self.snapshot(false);
                }
                () = sleep_until(deadline), if deadline.is_some() => self.stop().await,
            }
        }
        self.stop().await;
    }

    fn idle_deadline(&self) -> Option<Instant> {
        let since = self.idle_since?;
        (self.session.is_some() && self.config.idle != Duration::MAX).then(|| since + self.config.idle)
    }

    fn leases_changed(&mut self) {
        if self.leases.held() == 0 {
            self.idle_since.get_or_insert_with(Instant::now);
        } else {
            self.idle_since = None;
            if self.session.is_none() {
                self.status.send_modify(|s| s.start_error = None);
            }
        }
    }

    async fn handle(&mut self, command: Command) {
        match command {
            Command::SetSessionLimits { down, up } => self.set_limits(down, up),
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
                self.snapshot(true);
                let _ = reply.send(result);
            }
            Command::Pause(key, reply) => {
                let result = self.pause(key).await;
                self.snapshot(true);
                let _ = reply.send(result);
            }
            Command::Resume(key, reply) => {
                let result = self.resume(key).await;
                self.snapshot(true);
                let _ = reply.send(result);
            }
            Command::Release(key, reply) => {
                let result = self.release(key).await;
                self.snapshot(true);
                let _ = reply.send(result);
            }
            Command::Remove(key, reply) => {
                let result = self.remove(key).await;
                self.snapshot(true);
                let _ = reply.send(result);
            }
            Command::Recheck(key, reply) => {
                let result = self.recheck(key).await;
                self.snapshot(true);
                let _ = reply.send(result);
            }
            Command::Reannounce(key, reply) => {
                let _ = reply.send(self.reannounce(key).await);
            }
            Command::Pieces(key, reply) => {
                let _ = reply.send(self.pieces(key));
            }
            Command::Peers(key, reply) => {
                let _ = reply.send(self.peers(key));
            }
            Command::Apply { key, changes, reply } => self.change(key, changes, reply),
            Command::SetFiles { key, wanted, reply } => {
                let _ = reply.send(self.set_files(key, wanted).await);
            }
            Command::SetOpen { key, open, reply } => {
                let _ = reply.send(self.set_open(key, open).await);
            }
            Command::Lookup {
                request,
                magnet,
                progress,
                reply,
            } => self.lookup(request, *magnet, progress, reply).await,
            Command::CancelLookup { request } => {
                if let Some(task) = self.lookups.remove(&request) {
                    task.abort();
                }
            }
            Command::Watch { key, detail } => {
                if let Some(known) = self.torrents.get_mut(&key) {
                    known.detail = detail;
                }
            }
        }
    }

    pub(crate) fn handle_of(&self, key: HashKey) -> Result<(&Arc<Session>, Arc<ManagedTorrent>), TorrentError> {
        let session = self.session.as_ref().ok_or(TorrentError::NotLoaded)?;
        let handle = session.get(id(key)).ok_or(TorrentError::NotLoaded)?;
        Ok((session, handle))
    }

    /// librqbit stopped the torrent over an error; only adding it anew gets it going.
    fn broke(&self, key: HashKey) -> bool {
        self.handle_of(key).is_ok_and(|(_, h)| has_failed(&h))
    }

    /// Whether a torrent still here failed, or has other files, limits or trackers than it is added with now.
    fn outdated(&self, key: &HashKey, terms: &Terms, paths: &[Option<RelPath>], wanted: &BTreeSet<u32>) -> bool {
        let Some(known) = self.torrents.get(key) else {
            return false;
        };
        let placed = self
            .registry
            .get(key)
            .is_some_and(|p| p.paths == paths && p.wanted.read().is_ok_and(|w| *w == *wanted));
        !placed || known.terms != *terms || self.broke(*key)
    }

    async fn add(&mut self, mut spec: AddSpec) -> Result<(), TorrentError> {
        if spec.wanted.is_empty() {
            return Err(TorrentError::NothingSelected);
        }
        if self.session.is_none() && self.status.borrow().start_error.is_none() {
            self.start().await;
        }
        if self.session.is_none() {
            let why = self.status.borrow().start_error.clone();
            return Err(TorrentError::Engine(format!("the engine didn't start: {why:?}")));
        }
        let here = self.torrents.contains_key(&spec.key);
        if let Some(old) = here.then(|| self.registry.get(&spec.key)).flatten() {
            spec.placement.follow(&old);
        }
        let files = u32::try_from(spec.placement.paths.len()).unwrap_or(u32::MAX);
        spec.placement
            .wanted
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .clone_from(&spec.wanted);
        let terms = Terms {
            bytes: spec.bytes,
            peers: spec.peers,
            down_bps: spec.down_bps,
            up_bps: spec.up_bps,
            peer_limit: spec.peer_limit,
        };
        if self.outdated(&spec.key, &terms, &spec.placement.paths, &spec.wanted) {
            self.release(spec.key).await?;
        }
        for &file in &spec.wanted {
            self.registry.take_over_parts(spec.key, &spec.placement, file)?;
        }
        self.registry.register(spec.key, spec.placement);
        let asked = spec.open.as_ref().unwrap_or(&spec.wanted);
        let was_here = self.torrents.get(&spec.key).is_some_and(|k| k.open != spec.open);
        let met = self.met.take(&spec.key);
        let handle = match self.join_session(&terms, met, asked, spec.paused).await {
            Ok(handle) => handle,
            Err(e) => {
                self.registry.unregister(&spec.key);
                return Err(e);
            }
        };
        if was_here && let Some(session) = &self.session {
            ask_for(session, &handle, asked).await?;
        }
        let sizes: Arc<[u64]> = handle
            .with_metadata(|m| m.file_infos.iter().map(|f| f.len).collect::<Vec<_>>())
            .unwrap_or_default()
            .into();
        let total = sizes.iter().sum();
        let counted = self.torrents.get(&spec.key).map_or_default(|t| t.counted);
        self.torrents.insert(
            spec.key,
            Known {
                files,
                total,
                paused_at: spec.paused.then_some(self.tick),
                terms,
                waiting: Waiting::default(),
                settling: None,
                failed: None,
                detail: Detail::List,
                pieces_done: u64::MAX,
                counted,
                announced_at: None,
                peer_marks: PeerMarks::default(),
                buckets: None,
                sizes,
                open: spec.open,
            },
        );
        Ok(())
    }

    async fn lookup(
        &mut self,
        request: u64,
        magnet: saganak_domain::torrent::magnet::Magnet,
        progress: watch::Sender<crate::lookup::LookupProgress>,
        mut reply: crate::command::Reply<Arc<Vec<u8>>>,
    ) {
        if self.session.is_none() && self.status.borrow().start_error.is_none() {
            self.start().await;
        }
        let Some(session) = self.session.clone() else {
            let _ = reply.send(Err(TorrentError::Engine("the engine didn't start".into())));
            return;
        };
        self.lookups.retain(|_, task| !task.is_finished());
        let dht_on = self.config.dht;
        let first_attempt = self.config.first_attempt;
        let url = saganak_domain::torrent::magnet::build(&magnet.hash, magnet.name.as_deref(), &magnet.trackers);
        let trackers = u32::try_from(magnet.trackers.len()).unwrap_or(u32::MAX);
        let folder = self.config.data_dir.join("torrent").join("unused");
        let folder = folder.to_string_lossy().into_owned();
        let names_peers = !magnet.peers.is_empty();
        let options = move || AddTorrentOptions {
            list_only: true,
            output_folder: Some(folder.clone()),
            initial_peers: names_peers.then(|| magnet.peers.clone()),
            ..AddTorrentOptions::default()
        };
        let met = Arc::clone(&self.met);
        let task = tokio::spawn(async move {
            let started = Instant::now();
            let ticker = {
                let session = Arc::clone(&session);
                let progress = progress.clone();
                async move {
                    loop {
                        let elapsed = started.elapsed();
                        let nodes = session.get_dht().map_or(0, |d| d.stats().routing_table_size);
                        progress.send_replace(crate::lookup::LookupProgress {
                            elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                            trackers,
                            dht_on,
                            dht_nodes: u32::try_from(nodes).unwrap_or(u32::MAX),
                            peers_seen: 0,
                            phase: if dht_on && elapsed >= crate::lookup::DHT_AFTER {
                                crate::lookup::LookupPhase::WithDht
                            } else {
                                crate::lookup::LookupPhase::TrackersFirst
                            },
                        });
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            };
            let attempts = async {
                let mut n = 0;
                let mut failures = 0;
                loop {
                    let attempt = session.add_torrent(AddTorrent::from_url(url.as_str()), Some(options()));
                    match tokio::time::timeout(crate::lookup::attempt_time(first_attempt, n), attempt).await {
                        Ok(Err(_)) if names_peers && failures < crate::lookup::PEER_RETRIES => {
                            tokio::time::sleep(Duration::from_secs(1 << failures)).await;
                            failures += 1;
                        }
                        Ok(got) => return got,
                        Err(_) => n += 1,
                    }
                }
            };
            let fetch = tokio::time::timeout(crate::lookup::GIVE_UP_AFTER, attempts);
            let result = tokio::select! {
                () = ticker => unreachable!(),
                () = reply.closed() => return,
                got = fetch => got,
            };
            let answer = match result {
                Err(_) => Err(TorrentError::Engine("no peer sent the metadata in time".into())),
                Ok(Err(e)) => Err(e.into()),
                Ok(Ok(AddTorrentResponse::ListOnly(listed))) => {
                    let bytes = listed.torrent_bytes.to_vec();
                    crate::meta::read(&bytes, &crate::meta::ReadLimits::default()).map(|meta| {
                        if !meta.private {
                            met.keep(listed.info_hash.0, listed.seen_peers);
                        }
                        Arc::new(bytes)
                    })
                }
                Ok(Ok(_)) => Err(TorrentError::Engine("the torrent is already in the engine".into())),
            };
            let _ = reply.send(answer);
        });
        self.lookups.insert(request, task.abort_handle());
    }

    async fn pause(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let (session, handle) = self.handle_of(key)?;
        let last = fetched(&handle);
        if !handle.is_paused() {
            session.pause(&handle).await?;
        }
        let tick = self.tick;
        if let Some(known) = self.torrents.get_mut(&key) {
            known.counted.paused(last);
            known.paused_at.get_or_insert(tick);
        }
        let paused: Vec<_> = self
            .torrents
            .iter()
            .filter_map(|(k, t)| t.paused_at.map(|at| (*k, at, t.files)))
            .collect();
        for old in to_release(&paused, &self.budget) {
            let _ = self.release(old).await;
        }
        Ok(())
    }

    async fn resume(&mut self, key: HashKey) -> Result<(), TorrentError> {
        if self.torrents.get(&key).is_some_and(|t| t.waiting.changed) || self.broke(key) {
            return self.readd(key).await;
        }
        let (session, handle) = self.handle_of(key)?;
        if handle.is_paused() {
            crate::recheck::unpause(session, &handle).await?;
        }
        if let Some(known) = self.torrents.get_mut(&key) {
            known.paused_at = None;
        }
        Ok(())
    }

    async fn release(&mut self, key: HashKey) -> Result<(), TorrentError> {
        let dir = self.config.data_dir.join("torrent").join("session");
        let kept = crate::bitv::keep(&dir, &key, self.pieces(key).ok().as_ref().map(|p| &*p.have))?;
        self.remove(key).await?;
        if let Some(kept) = kept {
            crate::bitv::put_back(kept).await?;
        }
        Ok(())
    }

    async fn remove(&mut self, key: HashKey) -> Result<(), TorrentError> {
        self.torrents.remove(&key);
        if let Some(session) = &self.session
            && session.get(id(key)).is_some()
        {
            session.delete(id(key), false).await?;
        }
        self.registry.unregister(&key);
        Ok(())
    }

    /// Files selected afterwards first take over what the parts folder kept for them.
    async fn set_files(&mut self, key: HashKey, wanted: BTreeSet<u32>) -> Result<(), TorrentError> {
        if wanted.is_empty() {
            return Err(TorrentError::NothingSelected);
        }
        let (session, handle) = self.handle_of(key)?;
        if let Some(p) = self.registry.placement(&key) {
            let mut current = p.wanted.write().unwrap_or_else(PoisonError::into_inner);
            for &file in wanted.difference(&current) {
                self.registry.take_over_parts(key, &p, file)?;
            }
            current.clone_from(&wanted);
        }
        let open = self.torrents.get(&key).and_then(|k| k.open.as_ref());
        let open: Option<BTreeSet<u32>> = open.map(|o| o & &wanted).filter(|o| !o.is_empty());
        ask_for(session, &handle, open.as_ref().unwrap_or(&wanted)).await?;
        if let Some(known) = self.torrents.get_mut(&key) {
            known.open = open;
        }
        Ok(())
    }

    /// Only what librqbit asks peers for changes; files stay where they are.
    async fn set_open(&mut self, key: HashKey, open: Option<BTreeSet<u32>>) -> Result<(), TorrentError> {
        let (session, handle) = self.handle_of(key)?;
        let wanted = self.registry.placement(&key).ok_or(TorrentError::NotLoaded)?;
        let wanted = wanted.wanted.read().unwrap_or_else(PoisonError::into_inner).clone();
        let open = open.map(|o| &o & &wanted).filter(|o| !o.is_empty() && *o != wanted);
        ask_for(session, &handle, open.as_ref().unwrap_or(&wanted)).await?;
        if let Some(known) = self.torrents.get_mut(&key) {
            known.open = open;
        }
        Ok(())
    }

    /// Active torrents every tick, others every tenth; file progress only while someone looks at the files.
    pub(crate) fn snapshot(&mut self, now: bool) {
        self.tick += 1;
        let Some(session) = self.session.clone() else { return };
        let tick = self.tick;
        let old = self.snapshots.borrow().clone();
        let mut next = Snapshots::with_capacity(self.torrents.len());
        let api = librqbit::api::Api::new(Arc::clone(&session), None);
        for (key, known) in &mut self.torrents {
            let previous = old.get(key);
            let Some(handle) = session.get(id(*key)) else {
                if let (Some(why), Some(p)) = (&known.failed, previous) {
                    let state = EngineTorrentState::Error(why.clone());
                    next.insert(*key, TorrentSnapshot { state, ..p.clone() });
                }
                continue;
            };
            let active =
                handle.live().is_some() || handle.with_state(|s| matches!(s, ManagedTorrentState::Initializing(_)));
            if !now
                && !active
                && !tick.is_multiple_of(10)
                && let Some(p) = previous
                && !matches!(p.state, EngineTorrentState::Live | EngineTorrentState::Initializing)
            {
                next.insert(*key, p.clone());
                continue;
            }
            let mut snap = take_snapshot(&handle, known.total);
            if known.open.is_some()
                && snap.state != EngineTorrentState::Initializing
                && let Some(p) = self.registry.placement(key)
            {
                let wanted = p.wanted.read().unwrap_or_else(PoisonError::into_inner);
                count_all(&mut snap, &wanted, &handle.stats().file_progress, &known.sizes);
            }
            count_arriving(&mut snap, &handle, self.registry.arriving(key).1);
            let sum = known.counted.look(fetched(&handle));
            (snap.fetched_session, snap.downloaded_session) = (sum.all, sum.checked);
            if let Some(until) = known.settling {
                if snap.state == EngineTorrentState::Initializing
                    && Instant::now() < until
                    && let Some(p) = previous
                    && !matches!(p.state, EngineTorrentState::Error(_))
                {
                    next.insert(*key, p.clone());
                    continue;
                }
                known.settling = None;
            }
            let moved = previous.is_none_or(|p| p.have != snap.have || p.state != snap.state);
            if moved && snap.state != EngineTorrentState::Initializing {
                let progress = handle.stats().file_progress;
                self.registry.reconcile(key, &progress, &known.sizes);
            }
            if known.detail == Detail::Files && (now || tick.is_multiple_of(2)) {
                let mut progress = handle.stats().file_progress;
                let coming = if snap.arriving > 0 {
                    self.registry.arriving_files(key)
                } else {
                    Vec::new()
                };
                if let Some(p) = self.registry.placement(key) {
                    let wanted = p.wanted.read().unwrap_or_else(PoisonError::into_inner);
                    add_to_files(&mut progress, &known.sizes, &wanted, &coming);
                }
                snap.file_progress = Some(progress.into());
            } else if known.detail == Detail::Files {
                snap.file_progress = previous.and_then(|p| p.file_progress.clone());
            }
            if known.detail == Detail::Pieces {
                if snap.pieces_done != known.pieces_done
                    && let Ok((have, total)) = api.api_dump_haves(id(*key))
                {
                    known.buckets = Some(crate::pieces::buckets(&have, total, BUCKETS).into());
                    known.pieces_done = snap.pieces_done;
                }
                snap.buckets.clone_from(&known.buckets);
            }
            next.insert(*key, snap);
        }
        self.snapshots.send_replace(Arc::new(next));
        if now || tick.is_multiple_of(NETWORK_TICKS) {
            self.note_network(&session);
        }
    }

    /// The DHT's size, and whether a peer has ever reached us.
    // The filter type librqbit takes here isn't exported, so it can't be named.
    #[allow(clippy::default_trait_access)]
    fn note_network(&self, session: &Session) {
        let dht_nodes = session.get_dht().map_or(0, |d| d.stats().routing_table_size);
        let counters = session.stats_snapshot().counters;
        let blocked = counters.blocked_incoming + counters.blocked_outgoing;
        let incoming_seen = self.status.borrow().incoming_seen
            || self
                .torrents
                .keys()
                .filter_map(|key| session.get(id(*key))?.live())
                .any(|live| {
                    live.per_peer_stats_snapshot(Default::default())
                        .peers
                        .values()
                        .any(|p| p.counters.incoming_connections > 0)
                });
        self.status.send_if_modified(|s| {
            let changed = (s.dht_nodes, s.incoming_seen, s.blocked) != (dht_nodes, incoming_seen, blocked);
            (s.dht_nodes, s.incoming_seen, s.blocked) = (dht_nodes, incoming_seen, blocked);
            changed
        });
    }

    async fn apply_pauses(&mut self) {
        let keys = self.pauses.take();
        if keys.is_empty() || self.session.is_none() {
            return;
        }
        for key in keys {
            let _ = self.pause(key).await;
        }
        self.snapshot(true);
    }

    /// What a running engine can follow by itself. Torrents without a peer limit of their own come back with the new
    /// one.
    fn follow(&mut self, config: &EngineConfig) {
        self.config.idle = config.idle;
        self.config.first_attempt = config.first_attempt;
        if self.config.peer_limit == config.peer_limit {
            return;
        }
        self.config.peer_limit = config.peer_limit;
        for known in self.torrents.values_mut().filter(|t| t.terms.peer_limit == 0) {
            known.change_waits();
        }
    }

    async fn reconfigure(&mut self, config: EngineConfig) -> Reconfigured {
        let before = classify(&self.config, &config);
        if before == ConfigChange::WhenIdle && self.session.is_some() {
            self.follow(&config);
        }
        match classify(&self.config, &config) {
            ConfigChange::Unchanged => {
                self.pending = None;
                self.status.send_modify(|s| s.pending_reconfigure = false);
                if before == ConfigChange::Unchanged {
                    Reconfigured::Unchanged
                } else {
                    Reconfigured::Followed
                }
            }
            ConfigChange::RestartNow => {
                let was_running = self.session.is_some();
                self.stop().await;
                self.config = config;
                self.pending = None;
                self.status.send_modify(|s| s.pending_reconfigure = false);
                if was_running {
                    self.start().await;
                }
                Reconfigured::Restarted
            }
            ConfigChange::WhenIdle if self.session.is_none() => {
                self.config = config;
                Reconfigured::Restarted
            }
            ConfigChange::WhenIdle => {
                self.pending = Some(config);
                self.status.send_modify(|s| s.pending_reconfigure = true);
                Reconfigured::WhenIdle
            }
        }
    }

    /// Setting a limit starts librqbit's count anew, so it is set only when it changes.
    fn set_limits(&mut self, down: u64, up: u64) {
        let limits = LimitsConfig {
            download_bps: limit(down),
            upload_bps: limit(up),
        };
        if let Some(session) = &self.session {
            if limits.download_bps != self.limits.download_bps {
                session.ratelimits.set_download_bps(limits.download_bps);
            }
            if limits.upload_bps != self.limits.upload_bps {
                session.ratelimits.set_upload_bps(limits.upload_bps);
            }
        }
        self.limits = limits;
    }

    async fn start(&mut self) {
        if self.stopped {
            return;
        }
        match self.try_start().await {
            Ok(session) => {
                session.ratelimits.set_download_bps(self.limits.download_bps);
                session.ratelimits.set_upload_bps(self.limits.upload_bps);
                let listen = session.listen_addr();
                let utp = listen.is_some() && self.config.protocol != saganak_domain::torrent::PeerProtocol::Tcp;
                self.session = Some(session);
                self.idle_since = (self.leases.held() == 0).then(Instant::now);
                self.status.send_modify(|s| {
                    s.running = true;
                    s.blocked = 0;
                    s.listen = listen;
                    s.utp = utp;
                    s.start_error = None;
                });
                let _ = self.events.send(EngineEvent::Started);
            }
            Err(error) => self.status.send_modify(|s| s.start_error = Some(error)),
        }
    }

    async fn try_start(&self) -> Result<Arc<Session>, StartError> {
        let dir = self.config.data_dir.join("torrent");
        prepare(&dir, &self.config).map_err(|e| StartError::Other(e.to_string()))?;
        if let Some(addr) = self.config.listen
            && addr.port() != 0
            && !crate::ports::port_free(addr.port(), self.config.ipv4_only)
        {
            return Err(StartError::PortBusy(addr.port()));
        }
        #[cfg(unix)]
        let _ = librqbit::try_increase_nofile_limit();
        let open = || {
            let options = crate::session_options(&self.config, self.factory.clone_box());
            Session::new_with_opts(dir.join("unused"), options)
        };
        match open().await {
            Ok(session) => Ok(session),
            Err(first) if self.config.dht => {
                let file = dir.join("dht.json");
                if std::fs::rename(&file, file.with_extension("json.bad")).is_err() {
                    return Err(StartError::Dht(format!("{first:#}")));
                }
                open().await.map_err(|e| StartError::Dht(format!("{e:#}")))
            }
            Err(e) => {
                let text = format!("{e:#}");
                Err(if text.contains("blocklist") {
                    StartError::Blocklist(text)
                } else {
                    StartError::Other(text)
                })
            }
        }
    }

    async fn stop(&mut self) {
        self.torrents.clear();
        self.snapshots.send_replace(Arc::new(Snapshots::new()));
        let Some(session) = self.session.take() else { return };
        let handles: Vec<_> = session.with_torrents(|torrents| torrents.map(|(_, h)| Arc::clone(h)).collect());
        for handle in &handles {
            let _ = session.pause(handle).await;
        }
        session.stop().await;
        if !handles.is_empty() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        drop(session);
        self.registry.clear();
        if let Some(config) = self.pending.take() {
            self.config = config;
        }
        self.idle_since = None;
        self.status.send_modify(|s| {
            s.running = false;
            s.listen = None;
            s.dht_nodes = 0;
            s.pending_reconfigure = false;
        });
        let _ = self.events.send(EngineEvent::Stopped);
    }
}

const TICK: Duration = Duration::from_millis(500);
const NETWORK_TICKS: u64 = 10;

async fn ask_for(
    session: &Arc<Session>,
    handle: &Arc<ManagedTorrent>,
    files: &BTreeSet<u32>,
) -> Result<(), TorrentError> {
    let only: std::collections::HashSet<usize> = files.iter().map(|&i| i as usize).collect();
    session.update_only_files(handle, &only).await?;
    Ok(())
}

/// librqbit counts only the files it was told to ask for; the app wants to know about all that are wanted.
fn count_all(snap: &mut TorrentSnapshot, wanted: &BTreeSet<u32>, progress: &[u64], sizes: &[u64]) {
    let sum = |of: &[u64]| wanted.iter().filter_map(|i| of.get(*i as usize)).sum();
    snap.have = sum(progress);
    snap.selected = sum(sizes);
    snap.open_done = snap.finished;
    snap.finished = false;
}

fn count_arriving(snap: &mut TorrentSnapshot, handle: &Arc<ManagedTorrent>, unfinished: u64) {
    if handle.live().is_some() {
        snap.arriving = arriving(unfinished, snap.selected.saturating_sub(snap.have));
        snap.unfinished = unfinished;
    }
}

/// What it downloaded since it last started; `None` while it isn't running.
pub(crate) fn fetched(handle: &Arc<ManagedTorrent>) -> Option<Fetched> {
    let counters = handle.live()?.stats_snapshot();
    Some(Fetched {
        all: counters.fetched_bytes,
        checked: counters.downloaded_and_checked_bytes,
    })
}

fn take_snapshot(handle: &Arc<ManagedTorrent>, total: u64) -> TorrentSnapshot {
    let (state, checked) = handle.with_state(|s| match s {
        ManagedTorrentState::Initializing(i) => (EngineTorrentState::Initializing, i.get_checked_bytes()),
        ManagedTorrentState::Paused(_) => (EngineTorrentState::Paused, 0),
        ManagedTorrentState::Live(_) => (EngineTorrentState::Live, 0),
        ManagedTorrentState::Error(e) => (EngineTorrentState::Error(format!("{e:#}")), 0),
        ManagedTorrentState::None => (EngineTorrentState::Initializing, 0),
    });
    let mut snap = TorrentSnapshot {
        state,
        have: 0,
        arriving: 0,
        total,
        selected: total,
        down_bps: 0,
        up_bps: 0,
        uploaded_session: 0,
        downloaded_session: 0,
        fetched_session: 0,
        unfinished: 0,
        peers: PeerCounts::default(),
        finished: false,
        open_done: false,
        checked,
        pieces_done: 0,
        buckets: None,
        file_progress: None,
    };
    if let Some(live) = handle.live() {
        if let Some(hns) = live.get_hns() {
            snap.have = hns.have_bytes;
            snap.selected = hns.selected_bytes;
            snap.finished = hns.needed_bytes == 0;
        }
        snap.down_bps = live.down_speed_estimator().bps();
        snap.up_bps = live.up_speed_estimator().bps();
        snap.uploaded_session = live.get_uploaded_bytes();
        let counters = live.stats_snapshot();
        snap.pieces_done = counters.downloaded_and_checked_pieces;
        let p = counters.peer_stats;
        snap.peers = PeerCounts {
            connected: p.live,
            connecting: p.connecting,
            seeders: p.live_seeders,
            seen: p.seen,
        };
    } else if snap.state == EngineTorrentState::Paused {
        let totals = handle.stats();
        snap.have = totals.progress_bytes;
        snap.selected = totals.total_bytes;
        snap.finished = totals.finished;
    }
    snap
}

async fn sleep_until(deadline: Option<Instant>) {
    if let Some(at) = deadline {
        tokio::time::sleep_until(at).await;
    }
}

/// The engine always starts with an empty torrent list, the app adds its torrents back itself; and with a
/// fresh blocklist file, even an empty one.
fn prepare(dir: &Path, config: &EngineConfig) -> std::io::Result<()> {
    let session = dir.join("session");
    std::fs::create_dir_all(&session)?;
    crate::bitv::reset_session(&session)?;
    crate::bitv::recover_kept(&session)?;
    if let Some(parent) = config.blocklist.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::blocklist::write(
        &config.blocklist,
        &crate::blocklist::build(config.block_local, &config.banned, config.filter.as_deref()),
    )
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr, TcpListener};

    use saganak_domain::settings::Settings;

    use super::*;
    use crate::config::{NetFacts, config_from};

    fn test_config(dir: &Path) -> EngineConfig {
        let facts = NetFacts {
            test: true,
            ..NetFacts::default()
        };
        config_from(&Settings::default(), &facts, dir)
    }

    fn spawn(config: EngineConfig) -> EngineHandle {
        EngineHandle::spawn(config, StorageRegistry::new(crate::storage::HandleBudget::new(8)))
    }

    async fn wait_for(handle: &EngineHandle, what: impl Fn(&EngineStatus) -> bool) -> EngineStatus {
        let mut status = handle.status();
        let Ok(found) = tokio::time::timeout(Duration::from_secs(20), status.wait_for(|s| what(s))).await else {
            panic!("in time: {:?}", *handle.status().borrow());
        };
        found.expect("engine alive").clone()
    }

    #[tokio::test]
    async fn starts_with_a_lease_and_stops_when_idle() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let engine = spawn(test_config(dir.path()));
        let mut events = engine.subscribe();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!engine.status().borrow().running, "no lease, no engine");
        let lease = engine.lease(LeaseKind::Lookup(1));
        let status = wait_for(&engine, |s| s.running).await;
        let addr = status.listen.expect("listening");
        assert!(TcpListener::bind(addr).is_err(), "the port is taken by the engine");
        assert_eq!(events.recv().await.unwrap(), EngineEvent::Started);
        assert!(dir.path().join("torrent/session/session.json").exists());
        drop(lease);
        wait_for(&engine, |s| !s.running).await;
        assert_eq!(events.recv().await.unwrap(), EngineEvent::Stopped);
    }

    #[tokio::test]
    async fn a_busy_port_is_reported() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let held = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        let config = EngineConfig {
            listen: Some(SocketAddr::from((Ipv4Addr::LOCALHOST, port))),
            ..test_config(dir.path())
        };
        let engine = spawn(config);
        let _lease = engine.lease(LeaseKind::Lookup(1));
        let status = wait_for(&engine, |s| s.start_error.is_some()).await;
        assert_eq!(status.start_error, Some(StartError::PortBusy(port)));
        assert!(!status.running);
    }

    #[tokio::test]
    async fn commands_and_pauses_are_never_lost() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let config = test_config(dir.path());
        let engine = spawn(config.clone());
        let lease = engine.lease(LeaseKind::Lookup(1));
        wait_for(&engine, |s| s.running).await;
        for i in 0..1_000_u32 {
            let mut key = [0; 20];
            key[..4].copy_from_slice(&i.to_le_bytes());
            engine.pause_now(key);
        }
        let fewer = EngineConfig {
            peer_limit: 3,
            ..config.clone()
        };
        let quiet = EngineConfig {
            max_checking: 3,
            ..fewer.clone()
        };
        for (next, expected) in [
            (&fewer, Reconfigured::Followed),
            (&quiet, Reconfigured::WhenIdle),
            (&fewer, Reconfigured::Unchanged),
            (&quiet, Reconfigured::WhenIdle),
        ] {
            let answer = engine
                .call(|r| Command::Reconfigure(Box::new(next.clone()), r))
                .await
                .unwrap();
            assert_eq!(answer, expected);
            let pending = engine.status().borrow().pending_reconfigure;
            assert_eq!(pending, expected == Reconfigured::WhenIdle);
        }
        assert!(engine.pauses.is_empty());
        let loud = EngineConfig { lsd: true, ..config };
        let answer = engine.call(|r| Command::Reconfigure(Box::new(loud), r)).await.unwrap();
        assert_eq!(answer, Reconfigured::Restarted);
        wait_for(&engine, |s| s.running && !s.pending_reconfigure).await;
        engine.call(Command::Stop).await.unwrap();
        drop(lease);
        wait_for(&engine, |s| !s.running).await;
    }

    #[tokio::test]
    async fn a_stopped_engine_leaves_its_port_even_while_a_lease_is_held() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let engine = spawn(test_config(dir.path()));
        let mut events = engine.subscribe();
        let _lease = engine.lease(LeaseKind::Lookup(1));
        wait_for(&engine, |s| s.running).await;
        engine.call(Command::Stop).await.unwrap();
        let _another = engine.lease(LeaseKind::Lookup(2));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!engine.status().borrow().running);
        assert_eq!(events.recv().await.unwrap(), EngineEvent::Started);
        assert_eq!(events.recv().await.unwrap(), EngineEvent::Stopped);
        assert!(events.try_recv().is_err(), "it doesn't start again");
    }

    #[tokio::test]
    async fn the_app_runtime_is_never_blocked() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let engine = spawn(test_config(dir.path()));
        let _lease = engine.lease(LeaseKind::Lookup(1));
        let ticks = tokio::spawn(async {
            let mut late = Duration::ZERO;
            for _ in 0..50 {
                let at = Instant::now();
                tokio::time::sleep(Duration::from_millis(10)).await;
                late = late.max(at.elapsed().saturating_sub(Duration::from_millis(10)));
            }
            late
        });
        wait_for(&engine, |s| s.running).await;
        let late = ticks.await.unwrap();
        assert!(late < Duration::from_millis(500), "{late:?}");
    }
}
