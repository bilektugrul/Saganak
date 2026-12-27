use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

use bytes::Bytes;
use reqwest::header::CONTENT_RANGE;
use saganak_domain::download::ResumeSupport;
use saganak_domain::request::RequestOptions;
use saganak_domain::segments::SegmentState;
use saganak_net::Response;
use saganak_net::headers::{self, content_range};
use saganak_net::{DownloadError, HttpClient, NetCause, Prober, RangeRequest};
use tokio::sync::{Notify, watch};
use tokio::task::{JoinHandle, JoinSet};

use crate::events::EngineEvent;
use crate::patience::{LOOK_EVERY, Patience};
use crate::plan::{Plan, Seg, SplitRule};
use crate::sink::Sink;
use crate::sources::{KnownLimit, LinkRefresher, SAMPLE_LEN, Sample, Source};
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
/// The plain stream must beat this many average ranged connections before it replaces them all.
const PLAIN_FACTOR: u64 = 4;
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
/// How long a server must serve as many connections as it once allowed before one more is tried.
const RAISE_AFTER: Duration = Duration::from_secs(5);
/// With several addresses, one more connection than a limited server took is tried again after this long.
const LIMIT_PROBE: Duration = Duration::from_secs(10);
/// How often a connection without an address or a part looks again.
const IDLE_POLL: Duration = Duration::from_millis(100);
/// An address this many times slower than another free one gets no new requests and loses its connections one by one.
const MUCH_SLOWER: u64 = 2;
/// A speed measured this long is worth acting on.
pub(crate) const FAIR_MEASURE: Duration = Duration::from_secs(1);
const BALANCE_EVERY: Duration = Duration::from_millis(500);
/// A request that went on this long before going quiet shows the quiet spells before it are over.
const QUIET_FORGOTTEN: Duration = Duration::from_mins(1);
/// Connections an extra address may get before its speed is known.
const UNKNOWN_SHARE: usize = 2;
/// With several addresses, how long none of them may bring anything before the download fails.
const FRUITLESS: Duration = Duration::from_secs(20);
/// How many of the last requests tell how long a new one takes to bring a reply.
const OPENINGS_KEPT: usize = 9;
/// About how many places of the file other addresses are compared at.
const MAX_SAMPLES: usize = 6;
/// The slice size for addresses that serve only slices.
const SOURCE_CHUNK: u64 = 8 << 20;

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
    pub max_connections: Option<KnownLimit>,
    /// Where the link leads after redirects.
    pub served_from: Option<String>,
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
            served_from: None,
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
    /// How long a server must serve as many connections as it once allowed before one more is tried.
    pub raise_after: Duration,
    /// How long a quiet connection is waited for.
    pub patience: Patience,
    /// Split parts closer to their end when new connections get going quickly.
    pub quick_splits: bool,
}

impl Default for DownloaderOptions {
    fn default() -> Self {
        Self {
            checkpoint_interval: Duration::from_secs(2),
            restart_if_not_resumable: true,
            throttles: Vec::new(),
            network: None,
            refresher: None,
            raise_after: RAISE_AFTER,
            patience: Patience::default(),
            quick_splits: false,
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

#[allow(clippy::struct_excessive_bools)]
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
    /// Requests waiting for their reply.
    in_flight: usize,
    /// Its server refused it a connection.
    refused: bool,
    /// Its last failure.
    failure: Option<DownloadError>,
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
            in_flight: 0,
            refused: false,
            failure: None,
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
    /// The most connections it allowed in earlier downloads, and one more at a time while it serves them well when
    /// that was learned long ago (`old`).
    known: Option<usize>,
    known_at_start: usize,
    old: bool,
    at_cap_since: Option<Instant>,
    busy: usize,
    receiving: usize,
    in_flight: usize,
    peak: usize,
    peak_at: Option<Instant>,
    refused: bool,
    refused_at: Option<Instant>,
    /// The first refusal since it was last thought unlimited.
    refused_since: Option<Instant>,
    refusals: u32,
    rest_until: Option<Instant>,
    retry_after: Option<Duration>,
    reported: usize,
}

impl HostSlot {
    const fn limit(&self) -> usize {
        if self.refused { self.peak } else { 0 }
    }

    const fn forget_limit(&mut self) {
        self.refused = false;
        self.refused_since = None;
        self.peak = 0;
        self.peak_at = None;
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

enum Read {
    Data(Bytes),
    End,
    /// The connection is wanted elsewhere.
    LetGo,
}

enum StreamError {
    NoRoom,
    Refused(DownloadError),
    Failed(DownloadError),
    /// No address brings anything any more.
    Fatal(DownloadError),
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct State {
    plan: Plan,
    /// The most connections the person wants.
    asked: u16,
    known_total: Option<u64>,
    downloaded: u64,
    /// Connections reading data now.
    receiving: usize,
    /// Requests sent whose reply hasn't arrived.
    in_flight: usize,
    failed: bool,
    retry_after: Option<Duration>,
    last_data: Option<Instant>,
    /// How long the last requests took to bring a reply.
    openings: VecDeque<Duration>,
    /// When a connection was last let go although no other received anything either.
    tried_alone_at: Option<Instant>,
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
    /// More addresses are being checked, so a failing one isn't the end yet.
    expecting: usize,
    /// Failures since any address last brought data, and when the first came.
    fruitless: u32,
    fruitless_since: Option<Instant>,
    /// Goes up each time the link is refreshed.
    link_generation: u64,
    refresh_failed_at: Option<u64>,
}

impl State {
    /// The server an address is on, noted when new.
    fn host_of(&mut self, source: &Source) -> usize {
        let key = source.origin();
        let index = self.hosts.iter().position(|h| h.key == key).unwrap_or_else(|| {
            self.hosts.push(HostSlot {
                key,
                name: source.server(),
                ..HostSlot::default()
            });
            self.hosts.len() - 1
        });
        let slot = &mut self.hosts[index];
        if let Some(limit) = source.max_connections.filter(|k| k.most > 0)
            && slot.known.is_none_or(|known| known > usize::from(limit.most))
        {
            slot.known = Some(usize::from(limit.most));
            slot.known_at_start = usize::from(limit.most);
            slot.old = limit.old;
        }
        index
    }

    fn add_source(&mut self, source: Source) {
        let host = self.host_of(&source);
        if source.bounded && self.chunk == 0 {
            self.chunk = SOURCE_CHUNK;
        }
        self.sources.push(SourceSlot::new(source, host));
    }

    /// Several addresses can serve the file, even if some rest or are still being checked.
    fn several(&self) -> bool {
        self.expecting > 0 || self.sources.iter().filter(|s| !s.dropped).nth(1).is_some()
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

    /// The address for the next ranged request: requests are spread by speed, but one much slower than another free one
    /// gets none. One of unknown speed is tried with a few connections first.
    fn best_source(&self) -> Option<usize> {
        let now = Instant::now();
        let several = self.several();
        let avoided = self.avoids_link().then_some(0);
        let rates: Vec<u64> = (0..self.sources.len())
            .map(|i| if several { self.source_rate(i) } else { 0 })
            .collect();
        let free: Vec<(usize, u64)> = rates
            .into_iter()
            .enumerate()
            .filter(|(i, rate)| {
                let untried = several && *i != 0 && *rate == 0 && self.sources[*i].busy >= UNKNOWN_SHARE;
                Some(*i) != avoided && !untried && self.has_room(*i, several, now)
            })
            .collect();
        let fastest = free.iter().map(|(_, r)| *r).max().filter(|r| *r > 0).unwrap_or(1);
        free.into_iter()
            .filter(|(_, rate)| *rate == 0 || rate.saturating_mul(MUCH_SLOWER) >= fastest)
            .min_by_key(|(i, rate)| {
                let rate = if *rate == 0 { fastest } else { *rate };
                let load = u128::try_from(self.sources[*i].busy + 1).unwrap_or(1);
                (load * u128::from(fastest) * 1000 / u128::from(rate), *i)
            })
            .map(|(i, _)| i)
    }

    /// Moves connections to a better address: some off those much slower, else one when the load is uneven. Only a few
    /// move at a time, so the speeds can settle in between.
    fn rebalance(&mut self) {
        if !self.several() || self.plan.segs.iter().any(|s| s.moving) {
            return;
        }
        let Some(target) = self.best_source() else { return };
        let fast = self.source_rate(target);
        let measured = self
            .plan
            .segs
            .iter()
            .any(|s| s.connected && s.source == Some(target) && s.measured_for() >= FAIR_MEASURE);
        if fast > 0 && !measured && self.sources[target].rate == 0 {
            return;
        }
        let mut slow: Vec<(u64, &mut Seg)> = self
            .plan
            .segs
            .iter_mut()
            .filter(|s| s.source != Some(target) && s.live_rate().saturating_mul(MUCH_SLOWER) < fast)
            .filter_map(|s| s.movable().map(|left| (left, s)))
            .collect();
        slow.sort_by_key(|(left, _)| std::cmp::Reverse(*left));
        let moves = slow.len().div_ceil(2);
        for (_, seg) in slow.into_iter().take(moves) {
            seg.moving = true;
        }
        if moves == 0 {
            self.even_out(target, fast);
        }
    }

    /// Moves one connection from the busiest address, for its speed, to one with clearly less to do.
    fn even_out(&mut self, target: usize, fast: u64) {
        let rates: Vec<u64> = (0..self.sources.len()).map(|i| self.source_rate(i)).collect();
        let fast = if fast == 0 {
            rates.iter().copied().max().unwrap_or(0)
        } else {
            fast
        };
        // Loads are connections per speed, compared crosswise to stay in whole numbers.
        let busy = |i: usize| u64::try_from(self.sources[i].busy).unwrap_or(u64::MAX);
        let busiest = (0..self.sources.len())
            .filter(|i| *i != target && rates[*i] > 0 && self.sources[*i].busy > 1)
            .max_by(|a, b| {
                let (a, b) = (*a, *b);
                busy(a).saturating_mul(rates[b]).cmp(&busy(b).saturating_mul(rates[a]))
            });
        let Some(busiest) = busiest else { return };
        // A connection moves only when the busiest still has a quarter more to do than the target then has.
        let there = (busy(target) + 1).saturating_mul(rates[busiest]);
        if there.saturating_mul(5) >= busy(busiest).saturating_mul(fast).saturating_mul(4) {
            return;
        }
        let longest = self
            .plan
            .segs
            .iter_mut()
            .filter(|s| s.source == Some(busiest) && s.movable().is_some())
            .max_by_key(|s| s.remaining());
        if let Some(seg) = longest {
            seg.moving = true;
        }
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

    /// Limits that stayed the same for a while, or at the end all of them. Refusals of an address that never served
    /// say nothing about its server.
    fn settled_limits(&mut self, finished: bool) -> Vec<EngineEvent> {
        let sources = &self.sources;
        self.hosts
            .iter_mut()
            .enumerate()
            .filter(|(i, _)| sources.iter().any(|s| s.host == *i && s.refused && s.delivered > 0))
            .map(|(_, h)| h)
            .filter(|h| h.limit() > 0 && h.limit() != h.reported)
            .filter(|h| {
                let settled = |t: Option<Instant>| t.is_some_and(|t| t.elapsed() >= LIMIT_SETTLES);
                finished || (settled(h.peak_at) && settled(h.refused_since))
            })
            .map(|h| {
                h.reported = h.limit();
                EngineEvent::ServerLimit {
                    host: h.name.clone(),
                    limit: h.reported,
                }
            })
            .collect()
    }

    /// Lets servers whose limit was learned long ago serve one connection more at a time, up to what is asked for.
    /// Returns whether any may now.
    fn raise_limits(&mut self, after: Duration) -> (bool, Vec<EngineEvent>) {
        let now = Instant::now();
        let asked = usize::from(self.asked);
        let (mut grew, mut events) = (false, Vec::new());
        for host in self.hosts.iter_mut().filter(|h| h.old) {
            let Some(known) = host.known.filter(|_| !host.refused) else {
                host.old = false;
                continue;
            };
            if host.receiving < known {
                host.at_cap_since = None;
                continue;
            }
            if now.duration_since(*host.at_cap_since.get_or_insert(now)) < after {
                continue;
            }
            host.at_cap_since = None;
            if known < asked {
                host.known = Some(known + 1);
                grew = true;
                continue;
            }
            if known > host.known_at_start {
                host.old = false;
                host.known = None;
                events.push(EngineEvent::LimitRaised {
                    host: host.name.clone(),
                    limit: known,
                    lifted: true,
                });
            }
        }
        (grew, events)
    }

    /// Servers that served more connections than they once allowed, though not yet all that were asked for.
    fn raised_limits(&self) -> Vec<EngineEvent> {
        self.hosts
            .iter()
            .filter(|h| h.old && !h.refused)
            .filter_map(|h| Some((h, h.known?.min(h.peak))))
            .filter(|(h, served)| *served > h.known_at_start)
            .map(|(h, served)| EngineEvent::LimitRaised {
                host: h.name.clone(),
                limit: served,
                lifted: false,
            })
            .collect()
    }

    /// Leaves an address alone for a while and tells how long. Without another one to use it only waits a little, and
    /// the others get their chance again.
    fn set_aside(&mut self, index: usize) -> Option<Duration> {
        let now = Instant::now();
        let others = self
            .sources
            .iter()
            .enumerate()
            .any(|(i, s)| i != index && s.usable(now));
        let slot = &mut self.sources[index];
        // One more failure after it returns is enough.
        slot.strikes = SOURCE_STRIKES - 1;
        slot.breaks = SOURCE_BREAKS - 1;
        let step = slot.asides;
        slot.asides += 1;
        slot.rest_until = Some(now + backoff(u32::try_from(step + 1).unwrap_or(u32::MAX)));
        if !others {
            self.revive(index);
            return None;
        }
        let rest = ASIDE[step.min(ASIDE.len() - 1)];
        slot.aside_until = Some(now + rest);
        slot.recovering = true;
        Some(rest)
    }

    fn revive_if_none(&mut self, except: usize) {
        let now = Instant::now();
        if !self.sources.iter().any(|s| s.usable(now)) {
            self.revive(except);
        }
    }

    fn revive(&mut self, except: usize) {
        for (i, slot) in self.sources.iter_mut().enumerate() {
            if i != except {
                slot.aside_until = None;
            }
        }
    }

    /// Notes a failure while nothing arrives. Returns the error to end with once every address had its chances.
    fn fruitless(&mut self, index: usize, error: &DownloadError, max_retries: u32) -> Option<DownloadError> {
        self.sources[index].failure = Some(error.clone());
        if self.receiving > 0 || !self.several() {
            return None;
        }
        self.fruitless += 1;
        let since = *self.fruitless_since.get_or_insert_with(Instant::now);
        let live = u32::try_from(self.sources.iter().filter(|s| !s.dropped).count()).unwrap_or(1);
        (self.expecting == 0 && self.fruitless > max_retries.max(SOURCE_STRIKES) * live && since.elapsed() >= FRUITLESS)
            .then(|| self.last_failure())
    }

    /// Why the download can't go on; the link's own failure says the most.
    fn last_failure(&self) -> DownloadError {
        self.sources
            .iter()
            .find_map(|s| s.failure.clone())
            .unwrap_or_else(|| DownloadError::Unknown("No address for the file works any more".into()))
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
        let share = (planned / self.sources.iter().filter(|s| s.usable(now)).count().max(1))
            .min(known)
            .min(UNKNOWN_SHARE);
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
    fn wanted_connections(&self) -> usize {
        let used: Vec<usize> = self.sources.iter().filter(|s| !s.dropped).map(|s| s.host).collect();
        let allowed = self
            .hosts
            .iter()
            .enumerate()
            .filter(|(i, _)| used.contains(i))
            .map(|(_, h)| h.known.unwrap_or(usize::from(MAX_WORKERS)))
            .fold(0usize, usize::saturating_add);
        usize::from(self.asked).min(allowed.max(1))
    }

    /// Whether the connection in this place is one more than wanted.
    fn is_surplus(&self, worker: usize) -> bool {
        worker >= usize::from(self.asked) || (!self.several() && worker >= self.wanted_connections())
    }

    /// How many more connections the link's server can be asked for without going past a limit it showed.
    fn room(&self) -> usize {
        let host = &self.hosts[self.sources[0].host];
        if self.several() || !host.refused {
            usize::MAX
        } else {
            host.peak.saturating_sub(host.busy)
        }
    }

    fn note_opening(&mut self, took: Duration) {
        if self.openings.len() >= OPENINGS_KEPT {
            self.openings.pop_front();
        }
        self.openings.push_back(took);
    }

    /// When busy parts are split now. Servers that limit connections and those with mirrors beside them get fewer
    /// requests.
    fn split_rule(&self, min_split: u64) -> SplitRule {
        let host = &self.hosts[self.sources[0].host];
        let mut openings: Vec<Duration> = self.openings.iter().copied().collect();
        openings.sort_unstable();
        match openings.get(openings.len() / 2) {
            Some(opening) if !self.several() && !host.refused && host.known.is_none() => {
                SplitRule::quick(min_split, *opening)
            }
            _ => SplitRule::careful(min_split),
        }
    }

    /// Asks again for small tails that crawl while other connections are far faster.
    fn move_crawlers(&mut self) {
        let fastest = self.fastest();
        for seg in &mut self.plan.segs {
            let refused = seg.source.is_some_and(|i| self.hosts[self.sources[i].host].refused);
            if !seg.moving && !refused && seg.crawls_beside(fastest) {
                seg.crawls += 1;
                seg.moving = true;
            }
        }
    }

    /// The best speed a connection reached on its last part.
    fn fastest(&self) -> u64 {
        self.worker_rates.values().copied().max().unwrap_or(0)
    }

    /// How many closed connections may come back because there's work for them again: a part they left alone may have
    /// slowed down since.
    fn wanted_back(&self, can_segment: bool, rule: SplitRule) -> usize {
        if self.several() {
            return usize::MAX;
        }
        if self.plain_only || !self.plan.has_unclaimed_work(can_segment, rule, self.fastest()) {
            return 0;
        }
        let host = &self.hosts[self.sources[0].host];
        if !host.refused {
            return usize::MAX;
        }
        // A server that refused gets one try now and then, and only below what it allowed.
        let rested = host.refused_at.is_none_or(|t| t.elapsed() >= LIMIT_PROBE);
        usize::from(rested && host.busy < host.peak)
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
        let trial = self.plain_base.map(|(since, _)| since);
        let Some(started) = trial.or(self.plain_started) else {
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
        plain_wins(plain_rate, &rates).then(|| {
            self.range_penalty = true;
            let link = self.sources[0].host;
            self.hosts[link].old = false;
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

/// Whether one plain stream is worth more than every ranged connection together. Speeds differ between connections by
/// chance, so it has to win clearly.
fn plain_wins(plain: u64, ranged: &[u64]) -> bool {
    let count = ranged.len() as u64;
    ranged
        .iter()
        .sum::<u64>()
        .checked_div(count)
        .is_some_and(|average| plain > average.saturating_mul(PLAIN_FACTOR.max(count + 2)))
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
    /// One save at a time, held until the hook returned; `true` once the last one is done, so a late one changes
    /// nothing. Taken before `io` and `state`.
    saving: Mutex<bool>,
    /// Writers hold it shared while they reserve and write; a save holds it alone while it copies the positions, so
    /// they are all written.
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
                spec.connections
                    .min(spec.max_connections.map_or(u16::MAX, |known| known.most))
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
            served_from: spec.served_from.clone(),
            bounded: spec.bounded_chunk.is_some(),
        };
        let mut state = State {
            downloaded: plan.downloaded(),
            plan,
            asked: spec.connections.clamp(1, MAX_WORKERS),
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
                saving: Mutex::new(false),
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
            // Compared with the addresses known until now, one plain connection was the fastest; that's open again.
            st.plain_only = false;
            let planned = st.wanted_connections();
            st.make_room(planned, self.shared.spec.min_split);
        }
        self.shared.grown.notify_one();
    }

    /// While the returned guard lives, more addresses may come, so one that fails doesn't end the download.
    pub fn expect_sources(&self) -> Expecting {
        self.shared.lock().expecting += 1;
        Expecting(Arc::clone(&self.shared))
    }

    /// Bytes already downloaded, from all over the file, to compare other addresses with. Empty until every part has
    /// some or `hurry` settles for fewer.
    pub fn samples(&self, hurry: bool) -> Vec<Sample> {
        let places = {
            let _io = self.shared.io.write().unwrap_or_else(PoisonError::into_inner);
            let st = self.shared.lock();
            let long = |s: &&Seg| s.end.is_none_or(|end| end + 1 - s.start >= SAMPLE_LEN);
            let wanted = st.plan.segs.iter().filter(long).count();
            let mut ready: Vec<(u64, u64)> = st
                .plan
                .segs
                .iter()
                .filter(|s| s.pos - s.start >= SAMPLE_LEN)
                .map(|s| (s.start, s.pos))
                .collect();
            ready.sort_unstable();
            let Some(last) = ready.last().copied().filter(|_| hurry || ready.len() >= wanted) else {
                return Vec::new();
            };
            let step = ready.len().div_ceil(MAX_SAMPLES);
            let mut places: Vec<u64> = ready.iter().step_by(step).map(|(start, _)| *start).collect();
            places.extend([last.0, last.1 - SAMPLE_LEN]);
            places.sort_unstable();
            places.dedup();
            places
        };
        places
            .into_iter()
            .filter_map(|start| {
                let mut bytes = vec![0; usize::try_from(SAMPLE_LEN).ok()?];
                self.shared.sink.read_at(start, &mut bytes).ok()?;
                Some(Sample { start, bytes })
            })
            .collect()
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
        self.shared.lock().wanted_connections()
    }

    /// Changes how many connections a running download may use. More of them take part of the remaining work; the
    /// surplus stops where it is and the others go on from there. A download that can't be split keeps its one.
    pub fn set_connections(&self, connections: u16) {
        if !self.shared.spec.can_segment() {
            return;
        }
        {
            let mut st = self.shared.lock();
            st.asked = connections.clamp(1, MAX_WORKERS);
            let surplus: Vec<u64> = st
                .plan
                .segs
                .iter()
                .filter(|s| s.active && s.worker.is_some_and(|w| st.is_surplus(w)))
                .map(|s| s.start)
                .collect();
            for start in surplus {
                if let Some(seg) = st.plan.get_mut(start) {
                    seg.moving = true;
                }
            }
        }
        self.shared.grown.notify_one();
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
        shared.fill(&mut workers, &mut places, usize::MAX);
        let mut ticker = tokio::time::interval(shared.options.checkpoint_interval);
        ticker.tick().await;
        let mut balance = tokio::time::interval(BALANCE_EVERY);
        let mut saving: Option<JoinHandle<()>> = None;
        let mut left_at = None;
        loop {
            tokio::select! {
                joined = workers.join_next() => match joined {
                    None if shared.left_unfinished(&mut left_at) => {
                        shared.fill(&mut workers, &mut places, usize::MAX);
                    }
                    None => break,
                    Some(Ok((index, Ok(())))) => places[index] = false,
                    Some(Ok((_, Err(error)))) => return Err(error),
                    Some(Err(error)) => return Err(DownloadError::Unknown(format!("A connection stopped: {error}"))),
                },
                () = shared.grown.notified() => {
                    let room = shared.lock().room();
                    shared.fill(&mut workers, &mut places, room);
                }
                _ = balance.tick() => {
                    let more = shared.balance();
                    shared.fill(&mut workers, &mut places, more);
                }
                _ = ticker.tick() => {
                    if saving.as_ref().is_none_or(JoinHandle::is_finished) {
                        let shared = Arc::clone(shared);
                        saving = Some(tokio::task::spawn_blocking(move || shared.checkpoint(false)));
                    }
                    shared.report_limits(false);
                }
            }
        }
        shared.report_limits(true);
        if !shared.lock().plan.all_done() {
            return Err(DownloadError::Unknown("The download is incomplete".into()));
        }
        let last = Arc::clone(shared);
        let result = tokio::task::spawn_blocking(move || last.finish())
            .await
            .map_err(|e| DownloadError::Unknown(format!("Saving stopped: {e}")))??;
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
            self.shared.checkpoint(true);
        }
    }
}

/// See [`SegmentedDownloader::expect_sources`].
pub struct Expecting(Arc<Shared>);

impl Drop for Expecting {
    fn drop(&mut self) {
        let mut st = self.0.lock();
        st.expecting -= 1;
        if !st.several() {
            st.revive(usize::MAX);
        }
    }
}

/// Counts a request until its reply arrives, even if the wait is cancelled.
struct InFlight<'a> {
    shared: &'a Shared,
    host: usize,
    source: usize,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        let mut st = self.shared.lock();
        st.in_flight -= 1;
        st.hosts[self.host].in_flight -= 1;
        st.sources[self.source].in_flight -= 1;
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

type Workers = JoinSet<(usize, Result<(), DownloadError>)>;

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

    /// Saves how far each part is written; `last` is the final save, after which there are no more.
    fn checkpoint(&self, last: bool) {
        let mut closed = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        if *closed {
            return;
        }
        *closed = last;
        let snapshot = {
            let _io = self.io.write().unwrap_or_else(PoisonError::into_inner);
            let st = self.lock();
            if st.failed {
                return;
            }
            st.plan.snapshot()
        };
        if let Err(e) = self.sink.sync() {
            self.emit(&EngineEvent::CheckpointFailed(e.to_string()));
            return;
        }
        (self.hooks.on_checkpoint)(&snapshot);
    }

    /// The last save of a finished download.
    fn finish(&self) -> Result<Vec<SegmentState>, DownloadError> {
        let mut closed = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        self.sink
            .sync()
            .map_err(|e| DownloadError::Storage(format!("Could not write to disk: {e}")))?;
        let result = self.lock().plan.snapshot();
        (self.hooks.on_checkpoint)(&result);
        *closed = true;
        Ok(result)
    }

    fn report_limits(&self, finished: bool) {
        let events = {
            let mut st = self.lock();
            let mut events = st.settled_limits(finished);
            if finished {
                events.extend(st.raised_limits());
            }
            events
        };
        for event in &events {
            self.emit(event);
        }
    }

    /// Starts connections in free places, at most `most` of them.
    fn fill(self: &Arc<Self>, workers: &mut Workers, places: &mut Vec<bool>, most: usize) {
        if most == 0 {
            return;
        }
        let count = if self.spec.can_segment() {
            self.lock().wanted_connections()
        } else {
            1
        };
        if places.len() < count {
            places.resize(count, false);
        }
        let free = places.iter_mut().take(count).enumerate().filter(|(_, taken)| !**taken);
        for (index, taken) in free.take(most) {
            *taken = true;
            let shared = Arc::clone(self);
            workers.spawn(async move { (index, worker(shared, index).await) });
        }
    }

    /// Evens the work out between addresses and connections; returns how many more connections may start.
    fn balance(&self) -> usize {
        let back = {
            let mut st = self.lock();
            // Under a speed limit every address is slowed alike, so moving gains nothing.
            if self.options.throttles.iter().all(|t| t.rate() == 0) {
                st.rebalance();
                if self.spec.can_segment() {
                    st.move_crawlers();
                }
            }
            let rule = self.split_rule(&st);
            st.wanted_back(self.spec.can_segment(), rule)
        };
        if self.raise_limits() { usize::MAX } else { back }
    }

    fn raise_limits(&self) -> bool {
        if !self.spec.can_segment() {
            return false;
        }
        let (grew, events) = self.lock().raise_limits(self.options.raise_after);
        for event in &events {
            self.emit(event);
        }
        grew
    }

    /// Every connection closed though parts are left, as when the last one was taken away while the others had found
    /// nothing to do. Only once for the same progress, `left_at`.
    fn left_unfinished(&self, left_at: &mut Option<u64>) -> bool {
        let mut st = self.lock();
        let downloaded = Some(st.downloaded);
        if !self.spec.can_segment() || st.plan.all_done() || *left_at == downloaded {
            return false;
        }
        *left_at = downloaded;
        st.plain_only = false;
        true
    }

    fn next_work(&self, worker: usize) -> Next {
        let (start, event) = {
            let mut st = self.lock();
            if st.plain_only && st.plain_worker != Some(worker) {
                return Next::Done;
            }
            if self.spec.can_segment() && st.is_surplus(worker) {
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
                let rule = self.split_rule(&st);
                let Some((split, fresh)) = st.plan.split_slowest(rule, thief, several) else {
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
        // A part that isn't finished stopped for some reason, so its last speed says little about the connection.
        let rate = st.plan.get(start).filter(|s| s.is_done()).map_or(0, Seg::live_rate);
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
        // The first refusal can come from a request the server hasn't let go of yet, such as the probe's.
        if (refusals != 1 && st.limit_full()) || (st.receiving > 0 && refusals > LAG_RETRIES) {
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
        let st = self.lock();
        st.plan
            .has_unclaimed_work(self.spec.can_segment(), self.split_rule(&st), 0)
    }

    fn split_rule(&self, st: &State) -> SplitRule {
        if self.options.quick_splits {
            st.split_rule(self.spec.min_split)
        } else {
            SplitRule::careful(self.spec.min_split)
        }
    }

    /// A refusal status while its server serves or answers other requests means a connection limit. When it's the only
    /// address, one soon after data counts too; long after the last data the same status is a real error, such as an
    /// expired link. An address refused while only others on its server are served is at fault itself.
    fn is_connection_refusal(&self, index: usize, error: &DownloadError) -> bool {
        let st = self.lock();
        let slot = &st.sources[index];
        let host = &st.hosts[slot.host];
        let limited = if st.several() {
            slot.receiving > 0 || (slot.in_flight > 0 && host.receiving == 0)
        } else {
            host.receiving > 0 || host.in_flight > 0 || st.last_data.is_some_and(|t| t.elapsed() < REFUSAL_GRACE)
        };
        limited
            && matches!(
                error,
                DownloadError::Http { .. } | DownloadError::Quota { .. } | DownloadError::Network { .. }
            )
            && REFUSAL_CODES.contains(&error.http_code())
    }

    /// The reply brought all it held, though less than asked: some servers cap what one request gets.
    fn reply_complete(&self, start: u64) -> bool {
        self.lock()
            .plan
            .get(start)
            .is_some_and(|s| s.reply_last.is_some_and(|last| s.pos == last + 1))
    }

    /// The plain stream broke, so ranged connections go on in its place.
    fn plain_ended(&self) {
        let mut st = self.lock();
        if st.plain_only {
            st.plain_only = false;
            drop(st);
            self.grown.notify_one();
        }
    }

    fn seg_done(&self, start: u64) -> bool {
        self.lock().plan.get(start).is_none_or(Seg::is_done)
    }

    fn seg_pos(&self, start: u64) -> u64 {
        self.lock().plan.get(start).map_or(0, |s| s.pos)
    }

    /// Whether the network may be used; also once nobody decides that any more, as in [`Self::wait_for_network`].
    fn network_ok(&self) -> bool {
        self.options
            .network
            .as_ref()
            .is_none_or(|n| *n.borrow() || n.has_changed().is_err())
    }

    async fn wait_for_network(&self) {
        if let Some(network) = &self.options.network {
            let mut network = network.clone();
            let _ = network.wait_for(|ok| *ok).await;
        }
    }

    /// Downloads a part, trying again after failures.
    async fn download_segment(&self, start: u64) -> Result<Outcome, DownloadError> {
        while !self.seg_done(start) {
            if self.lock().plan.get(start).is_some_and(|s| s.moving) {
                return Ok(Outcome::Done);
            }
            self.wait_for_network().await;
            let before = self.seg_pos(start);
            let shrinks = self.lock().chunk_shrinks;
            let error = match self.stream_range(start).await {
                Ok(true) => return Ok(Outcome::Done),
                Ok(false) if self.seg_done(start) => return Ok(Outcome::Done),
                Ok(false) => {
                    let moved = self.seg_pos(start) > before || self.lock().chunk_shrinks != shrinks;
                    if moved {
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
                Err(StreamError::Fatal(error)) => return Err(error),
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
            let attempts = {
                let moved = self.seg_pos(start) > before;
                let mut st = self.lock();
                st.plan.get_mut(start).map_or(0, |seg| {
                    seg.attempts = if moved { 0 } else { seg.attempts + 1 };
                    seg.attempts
                })
            };
            self.emit(&EngineEvent::SegmentRetry {
                segment: start,
                message: error.to_string(),
                attempt: attempts,
                max_attempts: self.spec.max_retries,
            });
            let wait = error
                .retry_after()
                .unwrap_or_default()
                .min(MAX_RETRY_AFTER)
                .max(backoff(attempts));
            if attempts > self.spec.max_retries {
                let st = self.lock();
                return Err(if st.several() { st.last_failure() } else { error });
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
                if let Some(seg) = self.lock().plan.get_mut(start) {
                    seg.retry_at = Some(Instant::now() + wait);
                }
                tokio::time::sleep(wait).await;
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
        let refused = self.is_connection_refusal(index, &error);
        let over = self.lock().fruitless(index, &error, self.spec.max_retries);
        if let Some(last) = over {
            return StreamError::Fatal(last);
        }
        if refused {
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
            let host_index = st.sources[index].host;
            let retry_after = st.hosts[host_index].retry_after.take();
            let slot = &mut st.sources[index];
            slot.last_error = Some(error.to_string());
            if slot.usable(now) {
                slot.strikes += 1;
                slot.breaks += 1;
                if !several {
                    return StreamError::Failed(error);
                }
                let refused =
                    REFUSAL_CODES.contains(&error.http_code()) && !matches!(error, DownloadError::Quota { .. });
                let wrong = !error.is_retryable() && !refused || matches!(error.http_code(), 404 | 410);
                let host = slot.source.host();
                let rest = if wrong {
                    slot.dropped = true;
                    st.revive_if_none(index);
                    None
                } else if slot.strikes >= SOURCE_STRIKES || slot.breaks >= SOURCE_BREAKS {
                    if refused && (st.hosts[host_index].receiving == 0 || st.sources[index].delivered == 0) {
                        // It keeps refusing with nothing else open, or never served at all, so this wasn't a
                        // connection limit.
                        st.hosts[host_index].forget_limit();
                    }
                    let Some(rest) = st.set_aside(index) else {
                        return StreamError::Failed(DownloadError::network(error.to_string(), NetCause::Other));
                    };
                    Some(rest)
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
            st.sources[index].refused = true;
            let host = st.sources[index].host;
            let host = &mut st.hosts[host];
            host.refused = true;
            host.retry_after = None;
            host.refused_at = Some(now);
            host.refused_since.get_or_insert(now);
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
                        served_from: None,
                        bounded: p.bounded_ranges,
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
        let closed = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
        if *closed {
            return;
        }
        let _io = self.io.write().unwrap_or_else(PoisonError::into_inner);
        let snapshot = {
            let mut st = self.lock();
            let Some(seg) = st.plan.get_mut(start) else { return };
            let undone = seg.pos - seg.start;
            seg.pos = seg.start;
            st.downloaded -= undone;
            st.plan.snapshot()
        };
        // Saved before the bytes go, so a crash in between can't leave progress without them.
        (self.hooks.on_checkpoint)(&snapshot);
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
                if st.expecting > 0 {
                    return Err(StreamError::NoRoom);
                }
                return Err(StreamError::Failed(st.last_failure()));
            };
            let (source, host) = st.occupy(index);
            let slowed = st.range_penalty;
            if let Some(seg) = st.plan.get_mut(start) {
                seg.plain = plain;
                seg.read_from(index);
                seg.reply_last = None;
                seg.asked_at = Some(Instant::now());
                seg.asked_slowed = slowed;
            }
            if plain {
                st.plain_worker = worker;
            }
            (from, to, plain, st.chunk, index, source, host, st.link_generation)
        };
        let result = self.stream_from(start, index, &source, from, to, plain, chunk).await;
        self.lock().vacate(index, host, start);
        let result = match result {
            Ok(false) if !source.bounded && !self.seg_done(start) && !self.reply_complete(start) => Err(
                DownloadError::network("The server closed the connection early", NetCause::Closed),
            ),
            other => other,
        };
        match result {
            Err(error) => {
                if plain {
                    self.plain_ended();
                }
                Err(self.source_failed(start, index, generation, error).await)
            }
            Ok(done) => {
                self.lock().sources[index].breaks = 0;
                if plain && !self.seg_done(start) {
                    self.plain_ended();
                }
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
        let bounded = source.bounded && can_segment;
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
                st.sources[index].in_flight += 1;
                host
            };
            let _in_flight = InFlight {
                shared: self,
                host,
                source: index,
            };
            let since = Instant::now();
            let mut send = std::pin::pin!(self.client.send(request));
            loop {
                match tokio::time::timeout(LOOK_EVERY, send.as_mut()).await {
                    Ok(response) => {
                        let response = response?;
                        self.lock().note_opening(since.elapsed());
                        break response;
                    }
                    Err(_) if self.should_let_go(start, index) => return Ok(true),
                    Err(_) => self.check_quiet(start, since, true)?,
                }
            }
        };
        self.handle_response(
            start,
            index,
            response,
            from,
            send_range,
            bounded.then(|| asked.unwrap_or(chunk)),
        )
        .await
    }

    async fn handle_response(
        &self,
        start: u64,
        source: usize,
        mut response: Response,
        from: u64,
        sent_range: bool,
        slice: Option<u64>,
    ) -> Result<bool, DownloadError> {
        let code = response.status().as_u16();
        let to_end = match code {
            206 => self.check_partial(start, &response, from)?,
            200 if slice.is_some() && headers::is_html(response.headers()) => {
                self.shrink_chunk(slice.unwrap_or(0))?;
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
                self.check_whole(start, source, &response, sent_range, decoded)?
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
    fn check_partial(&self, start: u64, response: &Response, from: u64) -> Result<bool, DownloadError> {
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
        let mut st = self.lock();
        if let Some(seg) = st.plan.get_mut(start) {
            seg.reply_last = Some(range.last);
        }
        Ok(st.known_total.is_some_and(|total| range.last + 1 == total))
    }

    /// Checks a 200 reply; returns whether it runs to the end of the file.
    fn check_whole(
        &self,
        start: u64,
        source: usize,
        response: &Response,
        sent_range: bool,
        decoded: bool,
    ) -> Result<bool, DownloadError> {
        if sent_range {
            let mixed = self.lock().sources.iter().skip(1).any(|s| s.delivered > 0);
            if source != 0 || mixed {
                return Err(DownloadError::FileChanged(
                    "The server sent the whole file instead of the part asked for, so it may have changed".into(),
                ));
            }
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
        loop {
            if self.should_let_go(start, source) {
                return Ok(true);
            }
            if !self.network_ok() {
                // Letting go would start the file over, so the reply is kept and just not read.
                self.wait_for_network().await;
            }
            let remaining = self.lock().plan.get(start).map_or(0, Seg::remaining);
            if remaining == 0 {
                self.decide_if_plain(start);
                if to_end && (self.absorb_waiting(start).await || !self.seg_done(start)) {
                    continue;
                }
                return Ok(true);
            }
            let chunk = match self.next_chunk(start, source, response).await? {
                Read::Data(chunk) => chunk,
                Read::LetGo => return Ok(true),
                Read::End => {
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
                }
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

    async fn next_chunk(&self, start: u64, source: usize, response: &mut Response) -> Result<Read, DownloadError> {
        let since = Instant::now();
        loop {
            match tokio::time::timeout(LOOK_EVERY, response.chunk()).await {
                Ok(chunk) => return Ok(chunk?.map_or(Read::End, Read::Data)),
                Err(_) if self.should_let_go(start, source) => return Ok(Read::LetGo),
                Err(_) => self.check_quiet(start, since, false)?,
            }
        }
    }

    /// Whether a connection should stop here, though nothing is wrong with it: its part goes on elsewhere, or the
    /// network may not be used now.
    fn should_let_go(&self, start: u64, source: usize) -> bool {
        if self.spec.resume_support == ResumeSupport::Supported && !self.network_ok() {
            return true;
        }
        let st = self.lock();
        let Some(seg) = st.plan.get(start) else {
            return st.sources[source].removed;
        };
        let slow = st.plain_only || (st.range_penalty && source == 0);
        seg.moving || st.sources[source].removed || (slow && !seg.plain && !seg.asked_slowed)
    }

    /// Fails when a connection quiet since `since` seems stuck rather than waiting with everyone else.
    fn check_quiet(&self, start: u64, since: Instant, waiting_reply: bool) -> Result<(), DownloadError> {
        // Letting go of a file that can't resume would start it over; under a speed limit silence says nothing.
        if self.spec.resume_support != ResumeSupport::Supported || self.options.throttles.iter().any(|t| t.rate() > 0) {
            return Ok(());
        }
        let now = Instant::now();
        let mut st = self.lock();
        // This connection got nothing since then, so later data came to others.
        let others = st
            .last_data
            .map_or(Duration::ZERO, |t| t.saturating_duration_since(since));
        let alone = !waiting_reply
            && st.in_flight == 0
            && st
                .tried_alone_at
                .is_none_or(|t| now.duration_since(t) >= self.options.patience.alone);
        let tries = st.plan.get(start).map_or(0, |s| s.attempts.max(s.quiets));
        let quiet = now.duration_since(since);
        if !self
            .options
            .patience
            .is_over(quiet, others, alone, tries + u32::from(waiting_reply))
        {
            return Ok(());
        }
        if others.is_zero() {
            st.tried_alone_at = Some(now);
        }
        if let Some(seg) = st.plan.get_mut(start) {
            let went_well = seg
                .asked_at
                .is_some_and(|t| now.duration_since(t) >= quiet + QUIET_FORGOTTEN);
            seg.quiets = if went_well { 1 } else { seg.quiets + 1 };
        }
        Err(DownloadError::network("The connection went quiet", NetCause::Timeout))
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
        slot.failure = None;
        slot.strikes = 0;
        st.last_data = Some(now);
        st.fruitless = 0;
        st.fruitless_since = None;
        let plain = {
            let seg = st.plan.get_mut(start)?;
            seg.got(now, len);
            seg.plain
        };
        if st.plain_decided {
            return None;
        }
        if plain {
            st.plain_started.get_or_insert(now);
            // Without a ranged connection there's nothing to compare with yet; one may come later.
            if st
                .plain_base
                .is_some_and(|(since, _)| now.duration_since(since) >= PLAIN_TRIAL)
            {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_stream_has_to_beat_all_ranged_connections_together() {
        for (plain, ranged, wins) in [
            (3000, vec![1000; 7], false),
            (8000, vec![1000; 7], false),
            (9500, vec![1000; 7], true),
            (3900, vec![1000], false),
            (4100, vec![1000], true),
            (4100, Vec::new(), false),
        ] {
            assert_eq!(plain_wins(plain, &ranged), wins, "{plain} against {ranged:?}");
        }
    }
}
