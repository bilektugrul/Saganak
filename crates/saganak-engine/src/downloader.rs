use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

use reqwest::header::CONTENT_RANGE;
use saganak_domain::download::ResumeSupport;
use saganak_domain::request::RequestOptions;
use saganak_domain::segments::SegmentState;
use saganak_net::Response;
use saganak_net::headers::{self, content_range};
use saganak_net::{DownloadError, HttpClient, NetCause, Prober, RangeRequest};
use tokio::sync::watch;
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
}

/// An address the file comes from, as the screen shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub host: String,
    pub busy: usize,
    pub delivered: u64,
    pub dropped: bool,
    pub last_error: Option<String>,
}

struct SourceSlot {
    source: Source,
    busy: usize,
    delivered: u64,
    strikes: u32,
    dropped: bool,
    last_error: Option<String>,
}

impl SourceSlot {
    const fn new(source: Source) -> Self {
        Self {
            source,
            busy: 0,
            delivered: 0,
            strikes: 0,
            dropped: false,
            last_error: None,
        }
    }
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
    refused_any: bool,
    reported_limit: usize,
    peak_receiving: usize,
    retry_after: Option<Duration>,
    last_data: Option<Instant>,
    /// The server slows ranged requests, so only the plain request goes on.
    range_penalty: bool,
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
    /// Goes up each time the link is refreshed.
    link_generation: u64,
    refresh_failed_at: Option<u64>,
}

impl State {
    /// The free address with the fewest requests; the plain request only goes to the link itself.
    fn pick_source(&mut self, plain: bool) -> Option<(usize, Source)> {
        let index = if plain {
            (!self.sources[0].dropped).then_some(0)?
        } else {
            (0..self.sources.len())
                .filter(|i| !self.sources[*i].dropped)
                .min_by_key(|i| (self.sources[*i].busy, *i))?
        };
        let slot = &mut self.sources[index];
        slot.busy += 1;
        Some((index, slot.source.clone()))
    }

    fn live_sources(&self) -> usize {
        self.sources.iter().filter(|s| !s.dropped).count()
    }

    const fn server_limit(&self) -> usize {
        if self.refused_any { self.peak_receiving } else { 0 }
    }

    /// As many connections as the server allows are reading data.
    const fn limit_full(&self) -> bool {
        self.refused_any && self.receiving > 0 && self.receiving >= self.server_limit()
    }

    fn report_limit(&mut self) -> Option<EngineEvent> {
        let limit = self.server_limit();
        (limit > 0 && limit != self.reported_limit).then(|| {
            self.reported_limit = limit;
            EngineEvent::ServerLimit(limit)
        })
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
        if !self.refused_any && !plain_mode {
            return false;
        }
        match self.plan.absorb_next(start, plain_mode) {
            Some(taken_back) => {
                self.downloaded -= taken_back;
                true
            }
            None => false,
        }
    }

    /// Compares the plain stream with the ranged connections: a server that slows ranged requests serves the plain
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
            .filter(|s| !s.plain)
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
            spec.connections,
            spec.min_split,
        );
        let primary = Source {
            url: spec.url.clone(),
            options: spec.options.clone(),
            validator: spec.validator(),
        };
        let sources = std::iter::once(primary)
            .chain(spec.mirrors.iter().cloned())
            .map(SourceSlot::new)
            .collect();
        let state = State {
            sources,
            downloaded: plan.downloaded(),
            plan,
            known_total: spec.total,
            chunk: spec.bounded_chunk.unwrap_or(0),
            ..State::default()
        };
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
            }),
        }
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
        self.shared
            .lock()
            .sources
            .iter()
            .map(|s| SourceInfo {
                host: s.source.host(),
                busy: s.busy,
                delivered: s.delivered,
                dropped: s.dropped,
                last_error: s.last_error.clone(),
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
        let count = if shared.spec.can_segment() {
            shared.spec.connections.clamp(1, MAX_WORKERS)
        } else {
            1
        };
        for index in 0..usize::from(count) {
            workers.spawn(worker(Arc::clone(shared), index));
        }
        let mut ticker = tokio::time::interval(shared.options.checkpoint_interval);
        ticker.tick().await;
        loop {
            tokio::select! {
                joined = workers.join_next() => match joined {
                    None => break,
                    Some(Ok(Ok(()))) => {}
                    Some(Ok(Err(error))) => return Err(error),
                    Some(Err(error)) => return Err(DownloadError::Unknown(format!("A connection stopped: {error}"))),
                },
                _ = ticker.tick() => shared.checkpoint(),
            }
        }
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
struct InFlight<'a>(&'a Shared);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.lock().in_flight -= 1;
    }
}

/// Marks a connection as reading until it stops, even if cancelled.
struct Receiving<'a> {
    shared: &'a Shared,
    start: u64,
}

impl Drop for Receiving<'_> {
    fn drop(&mut self) {
        let mut st = self.shared.lock();
        st.receiving -= 1;
        if let Some(seg) = st.plan.get_mut(self.start) {
            seg.connected = false;
            seg.streaming = false;
        }
    }
}

async fn worker(shared: Arc<Shared>, index: usize) -> Result<(), DownloadError> {
    let mut refusals = 0u32;
    loop {
        let Some(start) = shared.next_work(index) else {
            return Ok(());
        };
        let result = shared.download_segment(start).await;
        shared.release(start);
        if !result? {
            refusals = 0;
            continue;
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

    fn next_work(&self, worker: usize) -> Option<u64> {
        let (start, event) = {
            let mut st = self.lock();
            if st.range_penalty && st.plain_worker != Some(worker) {
                return None;
            }
            if let Some(start) = st.plan.claim_idle() {
                (start, None)
            } else if self.spec.can_segment() {
                let thief = st.plan.rate_of(worker);
                let (split, fresh) = st.plan.split_slowest(self.spec.min_split, thief)?;
                let event = EngineEvent::SegmentSplit {
                    segment: split,
                    new_segment: fresh.start,
                    new_end: fresh.end.unwrap_or(0),
                };
                (fresh.start, Some(event))
            } else {
                return None;
            }
        };
        if let Some(seg) = self.lock().plan.get_mut(start) {
            seg.worker = Some(worker);
        }
        self.emit_opt(event);
        Some(start)
    }

    fn release(&self, start: u64) {
        if let Some(seg) = self.lock().plan.get_mut(start) {
            seg.worker = None;
            seg.active = false;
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

    /// A refusal status while others read, wait or just read means the server's connection limit; long after the
    /// last data the same status is a real error, such as an expired link.
    fn is_connection_refusal(&self, error: &DownloadError) -> bool {
        let st = self.lock();
        let others_busy = st.receiving > 0 || st.in_flight > 0;
        let recent = st.last_data.is_some_and(|t| t.elapsed() < REFUSAL_GRACE);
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

    /// Returns `true` when the server refused the connection and the part is left unfinished.
    async fn download_segment(&self, start: u64) -> Result<bool, DownloadError> {
        let mut attempts = 0u32;
        while !self.seg_done(start) {
            self.wait_for_network().await;
            let before = self.seg_pos(start);
            let shrinks = self.lock().chunk_shrinks;
            let error = match self.stream_range(start).await {
                Ok(true) => return Ok(false),
                Ok(false) if self.seg_done(start) => return Ok(false),
                Ok(false) => {
                    let moved = self.seg_pos(start) > before || self.lock().chunk_shrinks != shrinks;
                    if self.spec.bounded_chunk.is_some() && moved {
                        continue;
                    }
                    DownloadError::network("The server closed the connection early", NetCause::Closed)
                }
                Err(error) if self.is_connection_refusal(&error) => {
                    let event = {
                        let mut st = self.lock();
                        if let Some(seg) = st.plan.get_mut(start) {
                            seg.last_error = Some(error.to_string());
                        }
                        st.refused_any = true;
                        st.report_limit()
                    };
                    self.emit_opt(event);
                    return Ok(true);
                }
                Err(error) if !error.is_retryable() => {
                    if matches!(error, DownloadError::Storage(_)) {
                        self.lock().failed = true;
                    }
                    return Err(error);
                }
                Err(error) => error,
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
            tokio::time::sleep(backoff(attempts)).await;
        }
        Ok(false)
    }

    /// Decides what an address's error means. A link that expired is refreshed when possible; an address that keeps
    /// failing, or serves something else, is dropped while another works. Either way the part retries elsewhere.
    async fn source_failed(&self, index: usize, generation: u64, error: DownloadError) -> DownloadError {
        if matches!(error, DownloadError::Storage(_)) || self.is_connection_refusal(&error) {
            return error;
        }
        if index == 0 && error.is_link_expired() && self.refresh_link(generation).await {
            return DownloadError::network("The link expired and was refreshed", NetCause::Other);
        }
        let event = {
            let mut st = self.lock();
            let live = st.live_sources();
            let slot = &mut st.sources[index];
            slot.last_error = Some(error.to_string());
            if slot.dropped {
                // Another connection already gave this address up.
                None
            } else {
                slot.strikes += 1;
                let hopeless = !error.is_retryable() || error.is_link_expired() || slot.strikes >= SOURCE_STRIKES;
                if !(hopeless && live > 1) {
                    return error;
                }
                slot.dropped = true;
                Some(EngineEvent::SourceDropped {
                    host: slot.source.host(),
                    reason: error.to_string(),
                })
            }
        };
        self.emit_opt(event);
        DownloadError::network(format!("{error}; trying another address"), NetCause::Other)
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
            let slot = &mut st.sources[0];
            let host = source.host();
            slot.source = source;
            slot.dropped = false;
            slot.strikes = 0;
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
    async fn stream_range(&self, start: u64) -> Result<bool, DownloadError> {
        let can_segment = self.spec.can_segment();
        let (from, to, plain, chunk) = {
            let mut st = self.lock();
            let range_penalty = st.range_penalty;
            let chunk = st.chunk;
            let seg = st
                .plan
                .get_mut(start)
                .ok_or_else(|| DownloadError::Unknown("part vanished".into()))?;
            let bounded = self.spec.bounded_chunk.is_some() && can_segment;
            // The first request from the start sends no range: some servers slow ranged requests (download managers)
            // and serve a plain one at browser speed. Its reply runs to the end, and normal servers let it go once
            // its share is read.
            let plain = !bounded && can_segment && seg.pos == 0 && seg.start == 0 && !range_penalty;
            let worker = seg.worker;
            let (from, to) = (seg.pos, seg.end);
            let plain = plain && !st.sources[0].dropped;
            if let Some(seg) = st.plan.get_mut(start) {
                seg.plain = plain;
            }
            if plain {
                st.plain_worker = worker;
            }
            (from, to, plain, chunk)
        };
        let (index, source, generation) = {
            let mut st = self.lock();
            let generation = st.link_generation;
            let (index, source) = st
                .pick_source(plain)
                .ok_or_else(|| DownloadError::Unknown("No address for the file works any more".into()))?;
            (index, source, generation)
        };
        let result = self.stream_from(start, index, &source, from, to, plain, chunk).await;
        self.lock().sources[index].busy -= 1;
        match result {
            Err(error) => Err(self.source_failed(index, generation, error).await),
            ok => ok,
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
            self.lock().in_flight += 1;
            let _in_flight = InFlight(self);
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
                    self.lock().retry_after = Some(*wait);
                }
                return Err(error);
            }
            _ => return Err(DownloadError::Unknown(format!("Unexpected response: HTTP {code}"))),
        };
        let event = {
            let mut st = self.lock();
            if let Some(seg) = st.plan.get_mut(start) {
                seg.last_error = None;
                seg.retry_at = None;
                seg.connected = true;
                seg.streaming = to_end;
            }
            st.receiving += 1;
            st.peak_receiving = st.peak_receiving.max(st.receiving);
            let event = if st.refused_any { st.report_limit() } else { None };
            st.absorb_idle();
            event
        };
        let _receiving = Receiving { shared: self, start };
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
        loop {
            let remaining = {
                let st = self.lock();
                let seg = st.plan.get(start);
                if st.range_penalty && !seg.is_some_and(|s| s.plain) {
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
        if st.plain_decided {
            return None;
        }
        let plain = {
            let seg = st.plan.get_mut(start)?;
            seg.first_data.get_or_insert(now);
            seg.last_data = Some(now);
            seg.measured += len;
            seg.plain
        };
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
