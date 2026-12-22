use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

use reqwest::header::CONTENT_RANGE;
use saganak_domain::download::ResumeSupport;
use saganak_domain::request::RequestOptions;
use saganak_domain::segments::SegmentState;
use saganak_net::Response;
use saganak_net::headers::{self, content_range};
use saganak_net::{DownloadError, HttpClient, NetCause, Prober, RangeRequest};
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;

use crate::events::EngineEvent;
use crate::plan::{Plan, Seg};
use crate::sink::Sink;
use crate::sources::{LinkRefresher, Source};
use crate::throttle::Throttle;

const MIN_BOUNDED_CHUNK: u64 = 1 << 20;
const REFUSAL_CODES: [u16; 5] = [401, 403, 423, 429, 503];
const MAX_RETRY_AFTER: Duration = Duration::from_secs(3600);
/// A refusal this soon after data still means "too many connections", not an expired link.
const REFUSAL_GRACE: Duration = Duration::from_secs(90);
/// The first retry after a refusal while others read: the server usually just hasn't let go of a finished request.
const LAG_RETRY: Duration = Duration::from_millis(300);
const LAG_RETRIES: u32 = 4;
const PLAIN_TRIAL: Duration = Duration::from_secs(4);
const PLAIN_MIN_SAMPLE: Duration = Duration::from_millis(200);
const PLAIN_MIN_SAMPLE_BYTES: u64 = 512 * 1024;
const PLAIN_RATE_MIN: Duration = Duration::from_millis(100);
const PLAIN_FACTOR: u64 = 2;
const MAX_WORKERS: u16 = 64;
/// Failed tries in a row, without data, before a mirror is dropped.
const SOURCE_STRIKES: u32 = 3;
/// Broken replies in a row before a mirror is set aside, even if each brought some data.
const SOURCE_BREAKS: u32 = 5;
/// How long a failing address is left alone, longer each time.
const ASIDE: [Duration; 3] = [
    Duration::from_secs(30),
    Duration::from_secs(120),
    Duration::from_secs(300),
];
/// A connection limit is reported once it has stayed the same this long.
const LIMIT_SETTLES: Duration = Duration::from_secs(5);
/// With several addresses, one more connection than a limited server took is tried again after this long.
const LIMIT_PROBE: Duration = Duration::from_secs(10);
/// How often a connection without an address or a part looks again.
const IDLE_POLL: Duration = Duration::from_millis(100);

/// What to download and how hard to try.
#[derive(Clone, Debug)]
pub struct DownloadSpec {
    pub url: String,
    pub options: RequestOptions,
    pub total: Option<u64>,
    pub resume_support: ResumeSupport,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub connections: u16,
    /// The most connections the link's own server is known to allow.
    pub max_connections: Option<u16>,
    /// Parts with less than twice this left aren't split.
    pub min_split: u64,
    /// Failed tries in a row on one part before the download fails.
    pub max_retries: u32,
    /// Ask for at most this many bytes per request; for servers that send a page for open-ended requests.
    pub bounded_chunk: Option<u64>,
    /// Other addresses already checked to serve the same file; requests are spread over them.
    pub mirrors: Vec<Source>,
    /// The file's name; a compressed reply is kept as it is when the name says it is the archive itself.
    pub file_name: Option<String>,
}

impl DownloadSpec {
    pub fn new(url: impl Into<String>, total: Option<u64>, resume_support: ResumeSupport) -> Self {
        Self {
            url: url.into(),
            options: RequestOptions::default(),
            total,
            resume_support,
            etag: None,
            last_modified: None,
            connections: 8,
            max_connections: None,
            min_split: 512 * 1024,
            max_retries: 8,
            bounded_chunk: None,
            mirrors: Vec::new(),
            file_name: None,
        }
    }

    /// Several connections need ranges and a known size.
    pub fn can_segment(&self) -> bool {
        self.resume_support == ResumeSupport::Supported && self.total.is_some_and(|t| t > 0)
    }

    fn validator(&self) -> Option<String> {
        self.etag
            .clone()
            .filter(|e| headers::is_strong_etag(e))
            .or_else(|| self.last_modified.clone())
    }
}

pub struct DownloaderOptions {
    pub checkpoint_interval: Duration,
    /// Start over when a file without ranges loses its connection; else fail.
    pub restart_if_not_resumable: bool,
    pub throttles: Vec<Arc<Throttle>>,
    /// Downloads wait while this is `false`.
    pub network: Option<watch::Receiver<bool>>,
    /// Asked for a new address when the link stops working (401, 403, 404, 410).
    pub refresher: Option<LinkRefresher>,
}

impl Default for DownloaderOptions {
    fn default() -> Self {
        Self {
            checkpoint_interval: Duration::from_secs(2),
            restart_if_not_resumable: true,
            throttles: Vec::new(),
            network: None,
            refresher: None,
        }
    }
}

type CheckpointHook = Box<dyn Fn(&[SegmentState]) + Send + Sync>;
type EventHook = Box<dyn Fn(&EngineEvent) + Send + Sync>;

/// Called with progress that is safely on disk, and with events. They run on download threads and must not block.
pub struct Hooks {
    pub on_checkpoint: CheckpointHook,
    pub on_event: EventHook,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            on_checkpoint: Box::new(|_| {}),
            on_event: Box::new(|_| {}),
        }
    }
}

/// A part as the screen shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentInfo {
    pub state: SegmentState,
    pub active: bool,
    pub connected: bool,
    pub last_error: Option<String>,
    pub retry_at: Option<Instant>,
    pub worker: Option<usize>,
    /// The address it's read from, or was last asked from: an index into [`SegmentedDownloader::sources`].
    pub source: Option<usize>,
}

/// An address the file comes from, as the screen shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub url: String,
    pub host: String,
    pub busy: usize,
    /// Connections reading data from it now.
    pub receiving: usize,
    pub delivered: u64,
    /// Given up, or left alone for a while.
    pub dropped: bool,
    /// Taken out by the user.
    pub removed: bool,
    pub last_error: Option<String>,
    /// The connections its server allows, once it refused more.
    pub limit: Option<usize>,
}

struct SourceSlot {
    source: Source,
    /// Its server in [`State::hosts`].
    host: usize,
    busy: usize,
    receiving: usize,
    delivered: u64,
    /// Failures in a row without data.
    strikes: u32,
    /// Failed replies in a row, with or without data.
    breaks: u32,
    dropped: bool,
    removed: bool,
    /// Not asked before this moment after a failure.
    rest_until: Option<Instant>,
    aside_until: Option<Instant>,
    asides: usize,
    /// Set aside before and not heard from since.
    recovering: bool,
    last_error: Option<String>,
    /// The speed one of its connections reached lately.
    rate: u64,
}

impl SourceSlot {
    const fn new(source: Source, host: usize) -> Self {
        Self {
            source,
            host,
            busy: 0,
            receiving: 0,
            delivered: 0,
            strikes: 0,
            breaks: 0,
            dropped: false,
            removed: false,
            rest_until: None,
            aside_until: None,
            asides: 0,
            recovering: false,
            last_error: None,
            rate: 0,
        }
    }

    fn usable(&self, now: Instant) -> bool {
        !self.dropped && self.aside_until.is_none_or(|t| t <= now)
    }
}

/// A server and its connection limit, shared by every address on it.
#[derive(Default)]
struct HostSlot {
    /// Host and port.
    key: String,
    name: String,
    /// The most connections it allowed in earlier downloads.
    known: Option<usize>,
    busy: usize,
    receiving: usize,
    in_flight: usize,
    peak: usize,
    peak_at: Option<Instant>,
    refused: bool,
    refused_at: Option<Instant>,
    refusals: u32,
    rest_until: Option<Instant>,
    retry_after: Option<Duration>,
    reported: usize,
}

impl HostSlot {
    const fn limit(&self) -> usize {
        if self.refused { self.peak } else { 0 }
    }

    const fn full(&self) -> bool {
        self.refused && self.receiving > 0 && self.receiving >= self.peak
    }

    /// Whether one more request may go to it while other servers are there to take the work.
    fn has_room(&self, now: Instant) -> bool {
        if self.rest_until.is_some_and(|t| t > now) || self.known.is_some_and(|k| self.busy >= k) {
            return false;
        }
        let probe = usize::from(self.refused_at.is_none_or(|t| now.duration_since(t) >= LIMIT_PROBE));
        !self.refused || self.busy < self.peak.max(1) + probe
    }
}

/// What a connection does next.
enum Next {
    Part(u64),
    Wait,
    Done,
}

/// How a try at a part ended.
enum Outcome {
    Done,
    /// The server refused the connection.
    Refused,
    /// Every address is busy or resting.
    NoRoom,
}

enum StreamError {
    NoRoom,
    Refused(DownloadError),
    Failed(DownloadError),
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct State {
    plan: Plan,
    known_total: Option<u64>,
    downloaded: u64,
    /// Connections reading data now.
    receiving: usize,
    /// Requests sent whose reply hasn't arrived.
    in_flight: usize,
    failed: bool,
    retry_after: Option<Duration>,
    last_data: Option<Instant>,
    /// The link's server slows ranged requests, so it's only asked plainly.
    range_penalty: bool,
    /// The plain request beats everything else together, so only it goes on.
    plain_only: bool,
    /// The slice asked for per request in bounded mode; shrinks while the server sends pages.
    chunk: u64,
    chunk_shrinks: u32,
    plain_decided: bool,
    plain_worker: Option<usize>,
    plain_started: Option<Instant>,
    /// The plain stream's state when ranged connections began, so both are measured over the same time.
    plain_base: Option<(Instant, u64)>,
    /// The link itself first, then the mirrors.
    sources: Vec<SourceSlot>,
    hosts: Vec<HostSlot>,
    /// The speed each connection reached on its last part.
    worker_rates: HashMap<usize, u64>,
    /// Goes up each time the link is refreshed.
    link_generation: u64,
    refresh_failed_at: Option<u64>,
}

impl State {
    /// The server an address is on, noted when new.
    fn host_of(&mut self, source: &Source) -> usize {
        let key = source.origin();
        let known = source.max_connections.map(usize::from).filter(|k| *k > 0);
        if let Some(i) = self.hosts.iter().position(|h| h.key == key) {
            let slot = &mut self.hosts[i];
            slot.known = slot.known.into_iter().chain(known).min();
            i
        } else {
            self.hosts.push(HostSlot {
                key,
                name: source.host(),
                known,
                ..HostSlot::default()
            });
            self.hosts.len() - 1
        }
    }

    fn add_source(&mut self, source: Source) {
        let host = self.host_of(&source);
        self.sources.push(SourceSlot::new(source, host));
    }

    /// Several addresses can serve the file, even if some rest now.
    fn several(&self) -> bool {
        self.sources.iter().filter(|s| !s.dropped).nth(1).is_some()
    }

    fn has_room(&self, index: usize, several: bool, now: Instant) -> bool {
        let slot = &self.sources[index];
        slot.usable(now)
            && (!several || (slot.rest_until.is_none_or(|t| t <= now) && self.hosts[slot.host].has_room(now)))
    }

    /// The speed a connection to this address can be expected to reach, 0 when unknown.
    fn source_rate(&self, index: usize) -> u64 {
        let rates = self
            .plan
            .segs
            .iter()
            .filter(|s| s.connected && s.source == Some(index))
            .map(Seg::live_rate)
            .filter(|r| *r > 0);
        let (sum, count) = rates.fold((0u64, 0u64), |(sum, n), r| (sum.saturating_add(r), n + 1));
        sum.checked_div(count).unwrap_or(self.sources[index].rate)
    }

    /// Its ranged requests are slowed and another address can take them.
    fn avoids_link(&self) -> bool {
        let now = Instant::now();
        self.range_penalty && self.sources.iter().skip(1).any(|s| s.usable(now))
    }

    /// The address for the next ranged request. Requests are spread by speed; an unknown one counts as fast, so it's
    /// tried.
    fn best_source(&self) -> Option<usize> {
        let now = Instant::now();
        let several = self.several();
        let avoided = self.avoids_link().then_some(0);
        let free: Vec<(usize, u64)> = (0..self.sources.len())
            .filter(|i| Some(*i) != avoided && self.has_room(*i, several, now))
            .map(|i| (i, if several { self.source_rate(i) } else { 0 }))
            .collect();
        let fastest = free.iter().map(|(_, r)| *r).max().filter(|r| *r > 0).unwrap_or(1);
        free.into_iter()
            .min_by_key(|(i, rate)| {
                let rate = if *rate == 0 { fastest } else { *rate };
                let load = u128::try_from(self.sources[*i].busy + 1).unwrap_or(1);
                (load * u128::from(fastest) * 1000 / u128::from(rate), *i)
            })
            .map(|(i, _)| i)
    }

    fn occupy(&mut self, index: usize) -> (Source, usize) {
        let slot = &mut self.sources[index];
        slot.busy += 1;
        self.hosts[slot.host].busy += 1;
        (slot.source.clone(), slot.host)
    }

    fn vacate(&mut self, index: usize, host: usize, start: u64) {
        let rate = self
            .plan
            .get(start)
            .filter(|s| s.source == Some(index))
            .map_or(0, Seg::rate);
        let slot = &mut self.sources[index];
        slot.busy -= 1;
        if rate > 0 {
            slot.rate = if slot.rate == 0 {
                rate
            } else {
                u64::midpoint(slot.rate, rate)
            };
        }
        self.hosts[host].busy -= 1;
    }

    /// The limit the link's own server showed.
    fn server_limit(&self) -> usize {
        self.hosts[self.sources[0].host].limit()
    }

    /// Every address in use reads as many connections as its server allows.
    fn limit_full(&self) -> bool {
        let now = Instant::now();
        let mut usable = self.sources.iter().filter(|s| s.usable(now)).peekable();
        usable.peek().is_some() && usable.all(|s| self.hosts[s.host].full())
    }

    /// Limits that stayed the same for a while, or at the end all of them.
    fn settled_limits(&mut self, finished: bool) -> Vec<EngineEvent> {
        self.hosts
            .iter_mut()
            .filter(|h| h.limit() > 0 && h.limit() != h.reported)
            .filter(|h| finished || h.peak_at.is_some_and(|t| t.elapsed() >= LIMIT_SETTLES))
            .map(|h| {
                h.reported = h.limit();
                EngineEvent::ServerLimit {
                    host: h.name.clone(),
                    limit: h.reported,
                }
            })
            .collect()
    }

    /// Leaves an address alone for a while. Without another one to use, the others get their chance again.
    fn set_aside(&mut self, index: usize) -> Duration {
        let now = Instant::now();
        let slot = &mut self.sources[index];
        let rest = ASIDE[slot.asides.min(ASIDE.len() - 1)];
        slot.aside_until = Some(now + rest);
        slot.asides += 1;
        slot.recovering = true;
        // One more failure after it returns is enough.
        slot.strikes = SOURCE_STRIKES - 1;
        slot.breaks = SOURCE_BREAKS - 1;
        self.revive_if_none(index);
        rest
    }

    fn revive_if_none(&mut self, except: usize) {
        let now = Instant::now();
        if self.sources.iter().any(|s| s.usable(now)) {
            return;
        }
        for (i, slot) in self.sources.iter_mut().enumerate() {
            if i != except {
                slot.aside_until = None;
            }
        }
    }

    /// Another address works without trouble, so a failed part can go on there right away.
    fn healthy_elsewhere(&self) -> bool {
        let now = Instant::now();
        self.several() && (0..self.sources.len()).any(|i| self.sources[i].strikes == 0 && self.has_room(i, true, now))
    }

    /// Moves some connections to the address just added, so it helps before the running parts end. Those with the most
    /// left go; the plain request stays.
    fn make_room(&mut self, planned: usize, min_split: u64) {
        let now = Instant::now();
        let Some(added) = self.sources.last() else { return };
        let known = self.hosts[added.host].known.unwrap_or(usize::MAX);
        let share = (planned / self.sources.iter().filter(|s| s.usable(now)).count().max(1)).min(known);
        let busy: usize = self.sources.iter().map(|s| s.busy).sum();
        let moves = share.saturating_sub(planned.saturating_sub(busy));
        let mut parts: Vec<&mut Seg> = self
            .plan
            .segs
            .iter_mut()
            .filter(|s| s.connected && !s.plain && s.remaining() >= 2 * min_split)
            .collect();
        parts.sort_by_key(|s| std::cmp::Reverse(s.remaining()));
        for part in parts.into_iter().take(moves) {
            part.moving = true;
        }
    }

    /// How many connections make sense: what was asked for, but no more than the servers together allow.
    fn wanted_connections(&self, asked: u16) -> usize {
        let used: Vec<usize> = self.sources.iter().filter(|s| !s.dropped).map(|s| s.host).collect();
        let allowed = self
            .hosts
            .iter()
            .enumerate()
            .filter(|(i, _)| used.contains(i))
            .map(|(_, h)| h.known.unwrap_or(usize::from(MAX_WORKERS)))
            .fold(0usize, usize::saturating_add);
        usize::from(asked.clamp(1, MAX_WORKERS)).min(allowed.max(1))
    }

    /// When the server's limit is reached, waiting parts join the reading connection right before them instead of
    /// waiting their turn.
    fn absorb_idle(&mut self) {
        if !self.limit_full() {
            return;
        }
        let streaming: Vec<u64> = self
            .plan
            .segs
            .iter()
            .filter(|s| s.active && s.streaming && !s.is_done())
            .map(|s| s.start)
            .collect();
        for start in streaming {
            while self.absorb_next(start) {}
        }
    }

    /// With a connection limit (or in plain mode), a connection finishing its part reads the idle part behind it
    /// from the same reply instead of opening another request.
    fn absorb_next(&mut self, start: u64) -> bool {
        let Some(seg) = self.plan.get(start) else { return false };
        let plain_mode = self.range_penalty && seg.plain;
        let limited = seg.source.is_some_and(|i| self.hosts[self.sources[i].host].refused);
        if !limited && !plain_mode {
            return false;
        }
        let take_done = self.plain_only && seg.plain;
        match self.plan.absorb_next(start, take_done) {
            Some(taken_back) => {
                self.downloaded -= taken_back;
                true
            }
            None => false,
        }
    }

    /// Compares the plain stream with the link's own ranged connections: a server that slows ranged requests serves the plain
    /// one clearly faster, and gives it the whole speed once it's alone.
    fn decide_plain(&mut self, force: bool) -> Option<EngineEvent> {
        let now = Instant::now();
        let Some(started) = self.plain_started else {
            self.plain_decided |= force;
            return None;
        };
        let elapsed = now.duration_since(started);
        let measured = self.plan.segs.iter().find(|s| s.plain).map_or(0, |s| s.measured);
        let enough = elapsed >= PLAIN_MIN_SAMPLE || measured >= PLAIN_MIN_SAMPLE_BYTES;
        if (!force && elapsed < PLAIN_TRIAL) || !enough {
            self.plain_decided |= force;
            return None;
        }
        self.plain_decided = true;
        if self.plan.segs.len() < 2 {
            return None;
        }
        let plain = self.plan.segs.iter().find(|s| s.plain)?;
        let (since, base_bytes) = self.plain_base.or(plain.first_data.map(|t| (t, 0)))?;
        let window = millis(plain.last_data?.checked_duration_since(since)?);
        if window == 0 {
            return None;
        }
        let plain_rate = plain.measured.saturating_sub(base_bytes) * 1000 / window;
        let rates: Vec<u64> = self
            .plan
            .segs
            .iter()
            .filter(|s| !s.plain && s.source == Some(0))
            .filter(|s| match (s.first_data, s.last_data) {
                (Some(a), Some(b)) => b.duration_since(a) >= PLAIN_RATE_MIN,
                _ => false,
            })
            .map(Seg::rate)
            .collect();
        if rates.is_empty() {
            return None;
        }
        let ranged_rate = rates.iter().sum::<u64>() / rates.len() as u64;
        (plain_rate > ranged_rate * PLAIN_FACTOR).then(|| {
            self.range_penalty = true;
            let mirrors: u64 = self
                .plan
                .segs
                .iter()
                .filter(|s| s.connected && s.source.is_some_and(|i| i != 0))
                .map(Seg::live_rate)
                .sum();
            self.plain_only = plain_rate > mirrors;
            EngineEvent::RangeThrottled {
                plain_rate,
                ranged_rate,
            }
        })
    }
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

struct Shared {
    client: HttpClient,
    spec: DownloadSpec,
    sink: Arc<dyn Sink>,
    options: DownloaderOptions,
    hooks: Hooks,
    state: Mutex<State>,
    /// One link refresh at a time.
    refreshing: tokio::sync::Mutex<()>,
    /// Writers hold it shared while they reserve and write; a checkpoint holds it alone, so saved positions are
    /// always on disk.
    io: RwLock<()>,
    /// An address was added, so more connections may be useful.
    grown: Notify,
}

/// Downloads a file over many connections with dynamic splitting: a connection that finishes takes half of the part
/// with the most left, so one slow connection doesn't hold the rest up. Progress is reported only after it's synced
/// to disk, so even a sudden exit resumes safely. Without ranges one connection is used and restarts from zero on a
/// drop when allowed.
pub struct SegmentedDownloader {
    shared: Arc<Shared>,
}

impl SegmentedDownloader {
    pub fn new(
        client: HttpClient,
        spec: DownloadSpec,
        initial: &[SegmentState],
        sink: Arc<dyn Sink>,
        options: DownloaderOptions,
        hooks: Hooks,
    ) -> Self {
        let plan = Plan::new(
            initial,
            spec.total,
            spec.resume_support,
            spec.can_segment(),
            if spec.mirrors.is_empty() {
                spec.connections.min(spec.max_connections.unwrap_or(u16::MAX))
            } else {
                spec.connections
            },
            spec.min_split,
        );
        let primary = Source {
            url: spec.url.clone(),
            options: spec.options.clone(),
            validator: spec.validator(),
            max_connections: spec.max_connections,
        };
        let mut state = State {
            downloaded: plan.downloaded(),
            plan,
            known_total: spec.total,
            chunk: spec.bounded_chunk.unwrap_or(0),
            ..State::default()
        };
        for source in std::iter::once(primary).chain(spec.mirrors.iter().cloned()) {
            state.add_source(source);
        }
        Self {
            shared: Arc::new(Shared {
                client,
                spec,
                sink,
                options,
                hooks,
                state: Mutex::new(state),
                refreshing: tokio::sync::Mutex::new(()),
                io: RwLock::new(()),
                grown: Notify::new(),
            }),
        }
    }

    /// Lets a running download use another address, already checked to serve the same file.
    pub fn add_source(&self, source: Source) {
        if !self.shared.spec.can_segment() {
            return;
        }
        {
            let mut st = self.shared.lock();
            if st.sources.iter().any(|s| !s.removed && s.source.url == source.url) {
                return;
            }
            st.add_source(source);
            let planned = st.wanted_connections(self.shared.spec.connections);
            st.make_room(planned, self.shared.spec.min_split);
        }
        self.shared.grown.notify_one();
    }

    /// Stops using an address other than the link itself.
    pub fn remove_source(&self, url: &str) {
        let mut st = self.shared.lock();
        for i in 1..st.sources.len() {
            if st.sources[i].source.url == url {
                st.sources[i].dropped = true;
                st.sources[i].removed = true;
                st.revive_if_none(i);
            }
        }
    }

    /// How many connections the download opens with the addresses it has now.
    pub fn planned_connections(&self) -> usize {
        self.shared.lock().wanted_connections(self.shared.spec.connections)
    }

    pub fn downloaded_bytes(&self) -> u64 {
        self.shared.lock().downloaded
    }

    pub fn total_bytes(&self) -> Option<u64> {
        self.shared.lock().known_total
    }

    pub fn connection_count(&self) -> usize {
        self.shared.lock().receiving
    }

    /// When the server refused extra connections, how many it lets download at once; else 0.
    pub fn server_connection_limit(&self) -> usize {
        self.shared.lock().server_limit()
    }

    pub fn range_throttled(&self) -> bool {
        self.shared.lock().range_penalty
    }

    pub fn segments(&self) -> Vec<SegmentState> {
        self.shared.lock().plan.snapshot()
    }

    pub fn sources(&self) -> Vec<SourceInfo> {
        let now = Instant::now();
        let st = self.shared.lock();
        st.sources
            .iter()
            .map(|s| SourceInfo {
                url: s.source.url.clone(),
                host: s.source.host(),
                busy: s.busy,
                receiving: s.receiving,
                delivered: s.delivered,
                dropped: !s.usable(now),
                removed: s.removed,
                last_error: s.last_error.clone(),
                limit: Some(st.hosts[s.host].limit()).filter(|l| *l > 0),
            })
            .collect()
    }

    pub fn segment_infos(&self) -> Vec<SegmentInfo> {
        self.shared
            .lock()
            .plan
            .segs
            .iter()
            .map(|s| SegmentInfo {
                state: s.state(),
                active: s.active,
                connected: s.connected,
                last_error: s.last_error.clone(),
                retry_at: s.retry_at,
                worker: s.worker,
                source: s.source,
            })
            .collect()
    }

    /// Runs until the file is complete and returns the final parts. Dropping the future stops every connection and
    /// saves progress.
    pub async fn run(&self) -> Result<Vec<SegmentState>, DownloadError> {
        let shared = &self.shared;
        let mut guard = CheckpointOnDrop {
            shared: Arc::clone(shared),
            armed: true,
        };
        let mut workers = JoinSet::new();
        let mut places: Vec<bool> = Vec::new();
        let fill = |workers: &mut JoinSet<_>, places: &mut Vec<bool>| {
            let count = if shared.spec.can_segment() {
                shared.lock().wanted_connections(shared.spec.connections)
            } else {
                1
            };
            if places.len() < count {
                places.resize(count, false);
            }
            for (index, taken) in places.iter_mut().enumerate() {
                if !std::mem::replace(taken, true) {
                    let shared = Arc::clone(shared);
                    workers.spawn(async move { (index, worker(shared, index).await) });
                }
            }
        };
        fill(&mut workers, &mut places);
        let mut ticker = tokio::time::interval(shared.options.checkpoint_interval);
        ticker.tick().await;
        loop {
            tokio::select! {
                joined = workers.join_next() => match joined {
                    None => break,
                    Some(Ok((index, Ok(())))) => places[index] = false,
                    Some(Ok((_, Err(error)))) => return Err(error),
                    Some(Err(error)) => return Err(DownloadError::Unknown(format!("A connection stopped: {error}"))),
                },
                () = shared.grown.notified() => fill(&mut workers, &mut places),
                _ = ticker.tick() => {
                    shared.checkpoint();
                    shared.report_limits(false);
                }
            }
        }
        shared.report_limits(true);
        if !shared.lock().plan.all_done() {
            return Err(DownloadError::Unknown("The download is incomplete".into()));
        }
        shared
            .sink
            .sync()
            .map_err(|e| DownloadError::Storage(format!("Could not write to disk: {e}")))?;
        let result = shared.lock().plan.snapshot();
        (shared.hooks.on_checkpoint)(&result);
        guard.armed = false;
        Ok(result)
    }
}

/// Saves progress when a download stops early, however it stops.
struct CheckpointOnDrop {
    shared: Arc<Shared>,
    armed: bool,
}

impl Drop for CheckpointOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.shared.checkpoint();
        }
    }
}

/// Counts a request until its reply arrives, even if the wait is cancelled.
struct InFlight<'a> {
    shared: &'a Shared,
    host: usize,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        let mut st = self.shared.lock();
        st.in_flight -= 1;
        st.hosts[self.host].in_flight -= 1;
    }
}

/// Marks a connection as reading until it stops, even if cancelled.
struct Receiving<'a> {
    shared: &'a Shared,
    start: u64,
    source: usize,
    host: usize,
}

impl Drop for Receiving<'_> {
    fn drop(&mut self) {
        let mut st = self.shared.lock();
        st.receiving -= 1;
        st.sources[self.source].receiving -= 1;
        st.hosts[self.host].receiving -= 1;
        if let Some(seg) = st.plan.get_mut(self.start) {
            seg.connected = false;
            seg.streaming = false;
        }
    }
}

async fn worker(shared: Arc<Shared>, index: usize) -> Result<(), DownloadError> {
    let mut refusals = 0u32;
    loop {
        let start = match shared.next_work(index) {
            Next::Part(start) => start,
            Next::Wait => {
                tokio::time::sleep(IDLE_POLL).await;
                continue;
            }
            Next::Done => return Ok(()),
        };
        let result = shared.download_segment(start).await;
        shared.release(start, index);
        match result? {
            Outcome::Done => {
                refusals = 0;
                continue;
            }
            Outcome::NoRoom => {
                tokio::time::sleep(IDLE_POLL).await;
                continue;
            }
            // The refusing server rests; the part goes on at another one.
            Outcome::Refused if shared.lock().several() => continue,
            Outcome::Refused => {}
        }
        // A refused connection leaves its part to a reading connection. Refused while the limit is full, it's surplus
        // and closes; below the limit the server usually hasn't let go of a finished request yet, so it retries soon.
        refusals += 1;
        if shared.give_up_slot(start, refusals) {
            return Ok(());
        }
        let wait = shared.refusal_wait(refusals);
        let until = Instant::now() + wait;
        let (message, open) = {
            let mut st = shared.lock();
            let open = st.receiving;
            let seg = st.plan.get_mut(start);
            let message = seg.as_ref().and_then(|s| s.last_error.clone()).unwrap_or_default();
            if let Some(seg) = seg {
                seg.retry_at = Some(until);
            }
            (message, open)
        };
        shared.emit(&EngineEvent::ConnectionRefused {
            segment: start,
            message,
            open,
            retry_in: wait,
        });
        // The reading connections may finish everything during the wait.
        while shared.has_unclaimed_work() {
            if shared.give_up_slot(start, 0) {
                return Ok(());
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            tokio::time::sleep(left.min(Duration::from_secs(1))).await;
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit(&self, event: &EngineEvent) {
        (self.hooks.on_event)(event);
    }

    fn emit_opt(&self, event: Option<EngineEvent>) {
        if let Some(event) = event {
            self.emit(&event);
        }
    }

    fn checkpoint(&self) {
        let snapshot = {
            let io = self.io.write().unwrap_or_else(PoisonError::into_inner);
            if self.lock().failed {
                return;
            }
            if let Err(e) = self.sink.sync() {
                drop(io);
                self.emit(&EngineEvent::CheckpointFailed(e.to_string()));
                return;
            }
            self.lock().plan.snapshot()
        };
        (self.hooks.on_checkpoint)(&snapshot);
    }

    fn report_limits(&self, finished: bool) {
        let events = self.lock().settled_limits(finished);
        for event in &events {
            self.emit(event);
        }
    }

    fn next_work(&self, worker: usize) -> Next {
        let (start, event) = {
            let mut st = self.lock();
            if st.plain_only && st.plain_worker != Some(worker) {
                return Next::Done;
            }
            let several = st.several();
            let source = st.best_source();
            let idle = if several && !st.plan.all_done() {
                Next::Wait
            } else {
                Next::Done
            };
            if several && source.is_none() {
                return idle;
            }
            if let Some(start) = st.plan.claim_idle() {
                if let Some(seg) = st.plan.get_mut(start) {
                    seg.worker = Some(worker);
                }
                (start, None)
            } else if self.spec.can_segment() {
                let own = st.worker_rates.get(&worker).copied().unwrap_or(0);
                let thief = match source {
                    Some(i) if several => Some(st.source_rate(i)).filter(|r| *r > 0).unwrap_or(own),
                    _ => own,
                };
                let Some((split, fresh)) = st.plan.split_slowest(self.spec.min_split, thief, several) else {
                    return idle;
                };
                if let Some(seg) = st.plan.get_mut(fresh.start) {
                    seg.worker = Some(worker);
                }
                let event = EngineEvent::SegmentSplit {
                    segment: split,
                    new_segment: fresh.start,
                    new_end: fresh.end.unwrap_or(0),
                };
                (fresh.start, Some(event))
            } else {
                return Next::Done;
            }
        };
        self.emit_opt(event);
        Next::Part(start)
    }

    fn release(&self, start: u64, worker: usize) {
        let mut st = self.lock();
        let rate = st.plan.get(start).map_or(0, Seg::rate);
        if rate > 0 {
            st.worker_rates.insert(worker, rate);
        }
        if let Some(seg) = st.plan.get_mut(start) {
            seg.worker = None;
            seg.active = false;
            seg.moving = false;
        }
    }

    /// Whether a refused connection should close for good: the server's limit is full, or it keeps refusing while
    /// others read.
    fn give_up_slot(&self, start: u64, refusals: u32) -> bool {
        let mut st = self.lock();
        if st.limit_full() || (st.receiving > 0 && refusals > LAG_RETRIES) {
            if let Some(seg) = st.plan.get_mut(start) {
                seg.last_error = None;
                seg.retry_at = None;
            }
            st.absorb_idle();
            return true;
        }
        false
    }

    fn refusal_wait(&self, refusals: u32) -> Duration {
        let st = self.lock();
        if st.receiving > 0 || st.in_flight > 0 {
            return LAG_RETRY * (1 << refusals.saturating_sub(1).min(4));
        }
        // Follow Retry-After when given: hurried retries can bring a captcha or a ban.
        st.retry_after
            .unwrap_or_else(|| Duration::from_secs(15).min(Duration::from_secs(2) * refusals))
            .min(MAX_RETRY_AFTER)
    }

    fn has_unclaimed_work(&self) -> bool {
        self.lock()
            .plan
            .has_unclaimed_work(self.spec.can_segment(), self.spec.min_split)
    }

    /// A refusal status while its server serves or answers other requests means a connection limit. When it's the only
    /// address, one soon after data counts too; long after the last data the same status is a real error, such as an
    /// expired link.
    fn is_connection_refusal(&self, index: usize, error: &DownloadError) -> bool {
        let st = self.lock();
        let host = &st.hosts[st.sources[index].host];
        let others_busy = host.receiving > 0 || host.in_flight > 0;
        let recent = !st.several() && st.last_data.is_some_and(|t| t.elapsed() < REFUSAL_GRACE);
        (others_busy || recent)
            && matches!(error, DownloadError::Http { .. } | DownloadError::Network { .. })
            && REFUSAL_CODES.contains(&error.http_code())
    }

    fn seg_done(&self, start: u64) -> bool {
        self.lock().plan.get(start).is_none_or(Seg::is_done)
    }

    fn seg_pos(&self, start: u64) -> u64 {
        self.lock().plan.get(start).map_or(0, |s| s.pos)
    }

    async fn wait_for_network(&self) {
        if let Some(network) = &self.options.network {
            let mut network = network.clone();
            let _ = network.wait_for(|ok| *ok).await;
        }
    }

    /// Downloads a part, trying again after failures.
    async fn download_segment(&self, start: u64) -> Result<Outcome, DownloadError> {
        let mut attempts = 0u32;
        while !self.seg_done(start) {
            self.wait_for_network().await;
            let before = self.seg_pos(start);
            let shrinks = self.lock().chunk_shrinks;
            let error = match self.stream_range(start).await {
                Ok(true) => return Ok(Outcome::Done),
                Ok(false) if self.seg_done(start) => return Ok(Outcome::Done),
                Ok(false) => {
                    let moved = self.seg_pos(start) > before || self.lock().chunk_shrinks != shrinks;
                    if self.spec.bounded_chunk.is_some() && moved {
                        continue;
                    }
                    DownloadError::network("The server closed the connection early", NetCause::Closed)
                }
                Err(StreamError::NoRoom) => return Ok(Outcome::NoRoom),
                Err(StreamError::Refused(error)) => {
                    if let Some(seg) = self.lock().plan.get_mut(start) {
                        seg.last_error = Some(error.to_string());
                    }
                    return Ok(Outcome::Refused);
                }
                Err(StreamError::Failed(error)) if !error.is_retryable() => {
                    if matches!(error, DownloadError::Storage(_)) {
                        self.lock().failed = true;
                    }
                    return Err(error);
                }
                Err(StreamError::Failed(error)) => error,
            };
            if let Some(seg) = self.lock().plan.get_mut(start) {
                seg.last_error = Some(error.to_string());
            }
            if self.seg_pos(start) > before {
                attempts = 0;
            } else {
                attempts += 1;
            }
            self.emit(&EngineEvent::SegmentRetry {
                segment: start,
                message: error.to_string(),
                attempt: attempts,
                max_attempts: self.spec.max_retries,
            });
            if attempts > self.spec.max_retries {
                return Err(error);
            }
            if !self.spec.can_segment()
                && self.spec.resume_support == ResumeSupport::NotSupported
                && self.seg_pos(start) > 0
            {
                if !self.options.restart_if_not_resumable {
                    return Err(DownloadError::ResumeUnsupported(
                        "The server doesn't support resuming; the connection dropped".into(),
                    ));
                }
                self.emit(&EngineEvent::RestartingFromZero);
                self.reset_to_start(start);
            }
            if !self.lock().healthy_elsewhere() {
                tokio::time::sleep(backoff(attempts)).await;
            }
        }
        Ok(Outcome::Done)
    }

    /// Decides what an address's error means. A refusal only limits its own server. A link that expired is refreshed
    /// when possible. An address that serves something else is dropped while another works, and one that keeps failing
    /// is left alone for a while. Either way the part retries elsewhere.
    async fn source_failed(&self, start: u64, index: usize, generation: u64, error: DownloadError) -> StreamError {
        if matches!(error, DownloadError::Storage(_)) {
            return StreamError::Failed(error);
        }
        if self.is_connection_refusal(index, &error) {
            self.note_refusal(start, index, &error);
            return StreamError::Refused(error);
        }
        if index == 0 && error.is_link_expired() && self.refresh_link(generation).await {
            return StreamError::Failed(DownloadError::network(
                "The link expired and was refreshed",
                NetCause::Other,
            ));
        }
        let event = {
            let now = Instant::now();
            let mut st = self.lock();
            let several = st.several();
            let host = st.sources[index].host;
            let retry_after = st.hosts[host].retry_after.take();
            let slot = &mut st.sources[index];
            slot.last_error = Some(error.to_string());
            if slot.usable(now) {
                slot.strikes += 1;
                slot.breaks += 1;
                if !several {
                    return StreamError::Failed(error);
                }
                let refused = REFUSAL_CODES.contains(&error.http_code());
                let wrong = !error.is_retryable() && !refused || matches!(error.http_code(), 404 | 410);
                let host = slot.source.host();
                let rest = if wrong {
                    slot.dropped = true;
                    st.revive_if_none(index);
                    None
                } else if slot.strikes >= SOURCE_STRIKES || slot.breaks >= SOURCE_BREAKS {
                    Some(st.set_aside(index))
                } else {
                    slot.rest_until = Some(now + retry_after.unwrap_or(backoff(slot.strikes)).min(MAX_RETRY_AFTER));
                    return StreamError::Failed(DownloadError::network(error.to_string(), NetCause::Other));
                };
                Some(EngineEvent::SourceDropped {
                    host,
                    reason: error.to_string(),
                    rest,
                })
            } else {
                // Another connection already gave this address up.
                None
            }
        };
        self.emit_opt(event);
        StreamError::Failed(DownloadError::network(
            format!("{error}; trying another address"),
            NetCause::Other,
        ))
    }

    fn note_refusal(&self, start: u64, index: usize, error: &DownloadError) {
        let event = {
            let now = Instant::now();
            let mut st = self.lock();
            let several = st.several();
            let open = st.receiving;
            st.sources[index].last_error = Some(error.to_string());
            let host = st.sources[index].host;
            let host = &mut st.hosts[host];
            host.refused = true;
            host.retry_after = None;
            host.refused_at = Some(now);
            host.refusals += 1;
            let wait = LAG_RETRY * (1 << (host.refusals - 1).min(4));
            host.rest_until = Some(now + wait);
            several.then(|| EngineEvent::ConnectionRefused {
                segment: start,
                message: error.to_string(),
                open,
                retry_in: wait,
            })
        };
        self.emit_opt(event);
    }

    /// Asks for a fresh link once per expiry; it's used only if it serves a file of the same size with ranges.
    async fn refresh_link(&self, generation: u64) -> bool {
        let Some(refresher) = self.options.refresher.clone() else {
            return false;
        };
        let _one_at_a_time = self.refreshing.lock().await;
        {
            let st = self.lock();
            if st.link_generation != generation {
                return true;
            }
            if st.refresh_failed_at == Some(generation) {
                return false;
            }
        }
        let fresh = refresher().await;
        let checked = match fresh {
            Some(link) => {
                let options = link.options.unwrap_or_else(|| self.spec.options.clone());
                let probe = Prober::new(self.client.clone()).probe(&link.url, &options).await;
                probe
                    .ok()
                    .filter(|p| p.content_length == self.spec.total)
                    .map(|p| Source {
                        validator: p.etag.filter(|e| headers::is_strong_etag(e)).or(p.last_modified),
                        url: p.final_url,
                        options,
                        max_connections: None,
                    })
            }
            None => None,
        };
        let event = {
            let mut st = self.lock();
            let Some(source) = checked else {
                st.refresh_failed_at = Some(generation);
                return false;
            };
            st.link_generation += 1;
            let on = st.host_of(&source);
            let slot = &mut st.sources[0];
            let host = source.host();
            slot.source = source;
            slot.host = on;
            slot.dropped = false;
            slot.aside_until = None;
            slot.rest_until = None;
            slot.strikes = 0;
            slot.breaks = 0;
            slot.last_error = None;
            EngineEvent::LinkRefreshed { host }
        };
        self.emit(&event);
        true
    }

    fn reset_to_start(&self, start: u64) {
        let _io = self.io.write().unwrap_or_else(PoisonError::into_inner);
        let mut st = self.lock();
        let Some(seg) = st.plan.get_mut(start) else { return };
        let undone = seg.pos - seg.start;
        seg.pos = seg.start;
        st.downloaded -= undone;
        let _ = self.sink.truncate(0);
    }

    /// Downloads the rest of a part with one request; `Ok(true)` when the part finished.
    async fn stream_range(&self, start: u64) -> Result<bool, StreamError> {
        let can_segment = self.spec.can_segment();
        let bounded = self.spec.bounded_chunk.is_some() && can_segment;
        let (from, to, plain, chunk, index, source, host, generation) = {
            let mut st = self.lock();
            let several = st.several();
            let link_free = st.has_room(0, several, Instant::now());
            let Some(seg) = st.plan.get(start) else {
                return Err(StreamError::Failed(DownloadError::Unknown("part vanished".into())));
            };
            // The first request from the start sends no range: some servers slow ranged requests (download managers)
            // and serve a plain one at browser speed. Its reply runs to the end, and normal servers let it go once
            // its share is read.
            let plain = !bounded && can_segment && seg.pos == 0 && seg.start == 0 && !st.range_penalty && link_free;
            let (from, to, worker) = (seg.pos, seg.end, seg.worker);
            let Some(index) = (if plain { Some(0) } else { st.best_source() }) else {
                if several {
                    return Err(StreamError::NoRoom);
                }
                return Err(StreamError::Failed(DownloadError::Unknown(
                    "No address for the file works any more".into(),
                )));
            };
            let (source, host) = st.occupy(index);
            if let Some(seg) = st.plan.get_mut(start) {
                seg.plain = plain;
                seg.read_from(index);
            }
            if plain {
                st.plain_worker = worker;
            }
            (from, to, plain, st.chunk, index, source, host, st.link_generation)
        };
        let result = self.stream_from(start, index, &source, from, to, plain, chunk).await;
        self.lock().vacate(index, host, start);
        let result = match result {
            Ok(false) if !bounded && !self.seg_done(start) => Err(DownloadError::network(
                "The server closed the connection early",
                NetCause::Closed,
            )),
            other => other,
        };
        match result {
            Err(error) => Err(self.source_failed(start, index, generation, error).await),
            Ok(done) => {
                self.lock().sources[index].breaks = 0;
                Ok(done)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream_from(
        &self,
        start: u64,
        index: usize,
        source: &Source,
        from: u64,
        to: Option<u64>,
        plain: bool,
        chunk: u64,
    ) -> Result<bool, DownloadError> {
        let can_segment = self.spec.can_segment();
        let bounded = self.spec.bounded_chunk.is_some() && can_segment;
        let send_range = (can_segment || from > 0) && !plain;
        // Open-ended, so a connection finishing its part can read on from the same reply. Some servers answer an
        // open-ended range from zero like the whole file, so the first part is asked closed.
        let open_ended = !bounded && can_segment && from > 0;
        let mut asked = None;
        let range = send_range.then(|| {
            let last = if bounded {
                to.map(|t| t.min(from + chunk - 1))
            } else {
                to
            };
            asked = last.map(|l| l - from + 1);
            RangeRequest {
                first: from,
                last: if open_ended { None } else { last },
                if_range: source.validator.clone(),
            }
        });
        let request = self.client.get(&source.url, &source.options, range.as_ref());
        let response = {
            let host = {
                let mut st = self.lock();
                st.in_flight += 1;
                let host = st.sources[index].host;
                st.hosts[host].in_flight += 1;
                host
            };
            let _in_flight = InFlight { shared: self, host };
            self.client.send(request).await?
        };
        self.handle_response(start, index, response, from, send_range, asked.unwrap_or(chunk))
            .await
    }

    async fn handle_response(
        &self,
        start: u64,
        source: usize,
        mut response: Response,
        from: u64,
        sent_range: bool,
        asked: u64,
    ) -> Result<bool, DownloadError> {
        let code = response.status().as_u16();
        let to_end = match code {
            206 => self.check_partial(&response, from)?,
            200 if self.spec.bounded_chunk.is_some() && headers::is_html(response.headers()) => {
                self.shrink_chunk(asked)?;
                return Ok(false);
            }
            200 => {
                // A compressed whole reply is undone as it's read; its Content-Length is the compressed size.
                let decoded = !self.spec.can_segment()
                    && from == 0
                    && response
                        .encoding()
                        .is_some_and(|e| !self.spec.file_name.as_deref().is_some_and(|n| e.is_file_format(n)))
                    && response.decode_body();
                self.check_whole(start, &response, sent_range, decoded)?
            }
            416 => {
                let mut st = self.lock();
                if st.known_total.is_some_and(|total| from >= total)
                    && let Some(seg) = st.plan.get_mut(start)
                {
                    seg.end = Some(seg.pos.saturating_sub(1));
                    return Ok(true);
                }
                return Err(DownloadError::Http {
                    code,
                    message: "HTTP 416 Range not satisfiable".into(),
                });
            }
            c if c >= 400 => {
                let error = headers::error_from_response(response).await;
                if let DownloadError::Network {
                    retry_after: Some(wait),
                    ..
                } = &error
                {
                    let mut st = self.lock();
                    st.retry_after = Some(*wait);
                    let host = st.sources[source].host;
                    st.hosts[host].retry_after = Some(*wait);
                }
                return Err(error);
            }
            _ => return Err(DownloadError::Unknown(format!("Unexpected response: HTTP {code}"))),
        };
        let (event, host) = {
            let mut st = self.lock();
            if let Some(seg) = st.plan.get_mut(start) {
                seg.last_error = None;
                seg.retry_at = None;
                seg.connected = true;
                seg.streaming = to_end;
            }
            st.receiving += 1;
            let slot = &mut st.sources[source];
            slot.receiving += 1;
            let event = std::mem::take(&mut slot.recovering).then(|| EngineEvent::MirrorRecovered {
                host: slot.source.host(),
            });
            let index = slot.host;
            let host = &mut st.hosts[index];
            host.receiving += 1;
            host.refusals = 0;
            if host.receiving > host.peak {
                host.peak = host.receiving;
                host.peak_at = Some(Instant::now());
            }
            st.absorb_idle();
            (event, index)
        };
        let _receiving = Receiving {
            shared: self,
            start,
            source,
            host,
        };
        self.emit(&EngineEvent::ConnectionOpened { segment: start, code });
        self.emit_opt(event);
        self.read_body(start, source, &mut response, to_end).await
    }

    /// Checks a 206 reply; returns whether it runs to the end of the file.
    fn check_partial(&self, response: &Response, from: u64) -> Result<bool, DownloadError> {
        let range = content_range(response.headers());
        let Some(range) = range.filter(|r| r.first == from) else {
            let header = headers::text(response.headers(), CONTENT_RANGE).unwrap_or_default();
            return Err(DownloadError::ResumeUnsupported(format!(
                "The server returned a wrong range: {header}"
            )));
        };
        if let (Some(total), Some(now)) = (self.spec.total, range.total)
            && total != now
        {
            return Err(DownloadError::FileChanged(format!(
                "The file's size on the server changed ({total} → {now})"
            )));
        }
        Ok(self.lock().known_total.is_some_and(|total| range.last + 1 == total))
    }

    /// Checks a 200 reply; returns whether it runs to the end of the file.
    fn check_whole(
        &self,
        start: u64,
        response: &Response,
        sent_range: bool,
        decoded: bool,
    ) -> Result<bool, DownloadError> {
        if sent_range {
            if self.spec.can_segment() && self.lock().plan.segs.len() > 1 {
                return Err(if self.spec.etag.is_some() || self.spec.last_modified.is_some() {
                    DownloadError::FileChanged(
                        "The file on the server changed; it must be downloaded again from the start".into(),
                    )
                } else {
                    DownloadError::ResumeUnsupported("The server no longer supports resuming".into())
                });
            }
            if self.seg_pos(start) > start {
                self.reset_to_start(start);
            }
        }
        let length = response.content_length().filter(|l| *l > 0 && !decoded);
        if let (Some(total), Some(length)) = (self.spec.total, length)
            && total != length
        {
            return Err(DownloadError::FileChanged(
                "The file's size on the server changed".into(),
            ));
        }
        let mut st = self.lock();
        if self.spec.total.is_none()
            && let Some(length) = length
        {
            st.known_total = Some(length);
            if let Some(seg) = st.plan.get_mut(start) {
                seg.end = Some(length - 1);
            }
        }
        Ok(st.known_total.is_some())
    }

    /// The server sent a page instead of a slice of `asked` bytes: slices halve, down to a floor.
    fn shrink_chunk(&self, asked: u64) -> Result<(), DownloadError> {
        let event = {
            let mut st = self.lock();
            let shrunk = if asked > st.chunk {
                false
            } else if asked <= MIN_BOUNDED_CHUNK {
                return Err(DownloadError::network(
                    "The server sent a page instead of the file",
                    NetCause::Status,
                ));
            } else {
                st.chunk = MIN_BOUNDED_CHUNK.max(asked / 2);
                true
            };
            st.chunk_shrinks += 1;
            shrunk.then_some(EngineEvent::ChunkShrunk(st.chunk))
        };
        self.emit_opt(event);
        Ok(())
    }

    async fn read_body(
        &self,
        start: u64,
        source: usize,
        response: &mut Response,
        to_end: bool,
    ) -> Result<bool, DownloadError> {
        let slowed_before = self.lock().range_penalty;
        loop {
            let remaining = {
                let st = self.lock();
                let seg = st.plan.get(start);
                let plain = seg.is_some_and(|s| s.plain);
                let moving = seg.is_some_and(|s| s.moving);
                if moving
                    || st.sources[source].removed
                    || (!plain && !slowed_before && (st.plain_only || (st.range_penalty && source == 0)))
                {
                    return Ok(true);
                }
                seg.map_or(0, Seg::remaining)
            };
            if remaining == 0 {
                self.decide_if_plain(start);
                if to_end && (self.absorb_waiting(start).await || !self.seg_done(start)) {
                    continue;
                }
                return Ok(true);
            }
            let Some(chunk) = response.chunk().await? else {
                let mut st = self.lock();
                let Some(seg) = st.plan.get_mut(start) else {
                    return Ok(true);
                };
                if seg.end.is_none() {
                    let pos = seg.pos;
                    seg.end = Some(pos.saturating_sub(1));
                    st.known_total = Some(pos);
                    return Ok(true);
                }
                return Ok(seg.is_done());
            };
            let mut offset = 0;
            while offset < chunk.len() {
                let written = self.write_chunk(start, source, &chunk[offset..])?;
                for throttle in &self.options.throttles {
                    throttle.acquire(written).await;
                }
                offset += written;
                // The part split or finished; unless the part behind can be taken over, this share is done.
                if offset < chunk.len() {
                    self.decide_if_plain(start);
                    if !(to_end && self.absorb_waiting(start).await) {
                        return Ok(true);
                    }
                }
            }
        }
    }

    /// When the plain stream's part is full, it's time to compare it with the ranged connections.
    fn decide_if_plain(&self, start: u64) {
        let event = {
            let mut st = self.lock();
            let plain = st.plan.get(start).is_some_and(|s| s.plain);
            if plain && !st.plain_decided {
                st.decide_plain(true)
            } else {
                None
            }
        };
        self.emit_opt(event);
    }

    /// In plain mode, waits a moment for the connection of the part behind to let go, rather than open a new
    /// request.
    async fn absorb_waiting(&self, start: u64) -> bool {
        for _ in 0..30 {
            let waiting = {
                let mut st = self.lock();
                if st.absorb_next(start) {
                    return true;
                }
                let end = st.plan.get(start).and_then(|s| s.end);
                let plain = st.plan.get(start).is_some_and(|s| s.plain);
                st.range_penalty
                    && plain
                    && st
                        .plan
                        .segs
                        .iter()
                        .any(|s| s.active && Some(s.start) == end.map(|e| e + 1))
            };
            if !waiting {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }

    /// Reserves room in the part, writes, and counts. Returns how many bytes fit.
    fn write_chunk(&self, start: u64, source: usize, data: &[u8]) -> Result<usize, DownloadError> {
        let io = self.io.read().unwrap_or_else(PoisonError::into_inner);
        let (position, len) = {
            let mut st = self.lock();
            let Some(seg) = st.plan.get_mut(start) else {
                return Ok(0);
            };
            let len = match seg.end {
                None => data.len(),
                Some(end) => data
                    .len()
                    .min(usize::try_from((end + 1).saturating_sub(seg.pos)).unwrap_or(usize::MAX)),
            };
            if len == 0 {
                return Ok(0);
            }
            let position = seg.pos;
            seg.pos += len as u64;
            (position, len)
        };
        if let Err(e) = self.sink.write_at(position, &data[..len]) {
            self.lock().failed = true;
            return Err(DownloadError::Storage(format!("Could not write to disk: {e}")));
        }
        let event = self.record(start, source, len as u64);
        drop(io);
        self.emit_opt(event);
        Ok(len)
    }

    fn record(&self, start: u64, source: usize, len: u64) -> Option<EngineEvent> {
        let now = Instant::now();
        let mut st = self.lock();
        st.downloaded += len;
        let slot = &mut st.sources[source];
        slot.delivered += len;
        slot.strikes = 0;
        st.last_data = Some(now);
        let plain = {
            let seg = st.plan.get_mut(start)?;
            seg.first_data.get_or_insert(now);
            seg.last_data = Some(now);
            seg.measured += len;
            seg.plain
        };
        if st.plain_decided {
            return None;
        }
        if plain {
            let started = *st.plain_started.get_or_insert(now);
            if now.duration_since(started) >= PLAIN_TRIAL {
                return st.decide_plain(false);
            }
        } else if st.plain_base.is_none()
            && let Some(measured) = st.plan.segs.iter().find(|s| s.plain).map(|s| s.measured)
        {
            st.plain_base = Some((now, measured));
        }
        None
    }
}

fn backoff(attempt: u32) -> Duration {
    if attempt == 0 {
        Duration::from_millis(300)
    } else {
        Duration::from_secs(30).min(Duration::from_secs(1) * (1 << (attempt - 1).min(5)))
    }
}
