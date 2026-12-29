use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use saganak_domain::request::RequestOptions;
use saganak_domain::segments::SegmentState;
use saganak_engine::{EngineEvent, GatePermit, LOOK_EVERY, Patience, RateGate, SegmentInfo, Sink, Throttle};
use saganak_net::headers;
use saganak_net::{DownloadError, HttpClient, NetCause, RangeRequest, Response, Slice};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::crypto;
use crate::model::{ByteRange, Key, Media, StreamProgress};
use crate::pool::{ConnectionPool, Slot};

/// A stream that got data this recently counts as receiving even between two requests.
const RECEIVING_GRACE: Duration = Duration::from_secs(3);
const INIT: &str = "init.seg";
const MERGE_BUFFER: usize = 256 * 1024;
const MAX_WORKERS: u16 = 16;
/// The rest of a segment is asked for again when another connection was this many times faster, and not over and over.
const CRAWL_FACTOR: u64 = 8;
const MOST_CRAWLS: u32 = 2;
/// The status of a reply that holds only the range asked for.
const PARTIAL: u16 = 206;

/// A segment's state: `Done` waits in its own file, `Merged` is in the main file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentStatus {
    Pending,
    Downloading,
    Done,
    Merged,
    Failed,
    Skipped,
}

/// A segment on the stream management screen; `start` and `duration` in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamSegmentInfo {
    pub index: usize,
    pub start: f64,
    pub duration: f64,
    pub status: SegmentStatus,
    pub bytes: u64,
    pub error: Option<String>,
    /// The server that delivered it this session.
    pub source: Option<String>,
}

/// A server segments come from, with this session's counts and its learned request limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamSourceInfo {
    pub host: String,
    pub segments: usize,
    pub bytes: u64,
    pub active: usize,
    pub refused: usize,
    pub errors: usize,
    pub last_error: Option<String>,
    pub waiting: Duration,
    pub limit: u16,
    pub interval_ms: u64,
}

/// The stream's state, to explain a slowdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnosis {
    pub remaining: usize,
    pub average_segment: u64,
    pub active: usize,
    pub interval_ms: u64,
    pub mirrors: Vec<(String, Duration)>,
}

pub type GateFor = Arc<dyn Fn(&str) -> Arc<RateGate> + Send + Sync>;

pub struct StreamOptions {
    pub connections: u16,
    /// Where segments wait until they're joined.
    pub segment_dir: PathBuf,
    pub resume: Option<StreamProgress>,
    /// Failed segments to try again; all of them when `None`.
    pub retry: Option<BTreeSet<usize>>,
    pub throttles: Vec<Arc<Throttle>>,
    pub network: Option<watch::Receiver<bool>>,
    pub checkpoint_interval: Duration,
    pub max_retries: u32,
    /// The request gate of an address's server; limits are learned per server.
    pub gate_for: GateFor,
    /// Gives up when request limits let no segment through for this long.
    pub give_up_after: Duration,
    /// The connections every track of one download shares; without it each track has its own.
    pub pool: Option<Arc<ConnectionPool>>,
    /// This track's number in its download, as the pool reports it.
    pub track: usize,
    /// Append segments to the main file as they arrive instead of all at the end.
    pub join_early: bool,
    /// How long a quiet connection is waited for.
    pub patience: Patience,
    /// How long a connection's speed is measured, and the least time a crawling segment must still need to be asked
    /// for again.
    pub crawl_after: Duration,
}

impl StreamOptions {
    pub fn new(connections: u16, segment_dir: impl Into<PathBuf>) -> Self {
        let gate = Arc::new(RateGate::new(connections, None));
        Self {
            connections,
            segment_dir: segment_dir.into(),
            resume: None,
            retry: None,
            throttles: Vec::new(),
            network: None,
            checkpoint_interval: Duration::from_secs(2),
            max_retries: 8,
            gate_for: Arc::new(move |_| Arc::clone(&gate)),
            give_up_after: Duration::from_mins(15),
            pool: None,
            track: 0,
            join_early: false,
            patience: Patience::default(),
            crawl_after: Duration::from_secs(5),
        }
    }
}

type ProgressHook = Box<dyn Fn(&StreamProgress) + Send + Sync>;
type EventHook = Box<dyn Fn(&EngineEvent) + Send + Sync>;

pub struct StreamHooks {
    pub on_checkpoint: ProgressHook,
    pub on_event: EventHook,
}

impl Default for StreamHooks {
    fn default() -> Self {
        Self {
            on_checkpoint: Box::new(|_| {}),
            on_event: Box::new(|_| {}),
        }
    }
}

#[derive(Default)]
struct SourceCounter {
    segments: usize,
    bytes: u64,
    active: usize,
    refused: usize,
    errors: usize,
    last_error: Option<String>,
}

struct State {
    status: Vec<SegmentStatus>,
    sizes: Vec<u64>,
    served_by: Vec<Option<String>>,
    failed: BTreeMap<usize, String>,
    skipped: Vec<usize>,
    /// Segments from the start already joined or skipped.
    prefix: usize,
    finished: bool,
    last_progress: Instant,
    last_data: Option<Instant>,
    /// When a request was last given up although no other received anything either.
    tried_alone_at: Option<Instant>,
    last_checkpoint: Instant,
    sources: BTreeMap<String, SourceCounter>,
    queue: VecDeque<usize>,
    /// Segment files already in the main file, removed once a checkpoint records them.
    joined: Vec<PathBuf>,
}

struct Inner {
    client: HttpClient,
    media: Media,
    request: RequestOptions,
    options: StreamOptions,
    sink: Arc<dyn Sink>,
    hooks: StreamHooks,
    starts: Vec<f64>,
    state: Mutex<State>,
    /// Bytes in the main file.
    written: AtomicU64,
    /// Bytes of segments waiting in their own files.
    stored: AtomicU64,
    /// Bytes received by requests still running.
    pending: AtomicI64,
    /// Everything received so far, only ever growing.
    received: AtomicU64,
    active: AtomicUsize,
    merge_total: AtomicU64,
    merge_done: AtomicU64,
    keys: tokio::sync::Mutex<HashMap<String, [u8; 16]>>,
    /// Held while segments go into the main file, and while a checkpoint reads how far that got; `true` once a
    /// download has made its last checkpoint, so work left over from it changes nothing.
    joining: Mutex<bool>,
    pool: Arc<ConnectionPool>,
}

/// Downloads a media playlist: segments come down in parallel, each into its own file; a segment the server keeps
/// refusing is marked failed instead of stopping the download. `merge` then appends them to the main file in order,
/// skipping failed ones. On resume, downloaded segments are known from their files. Encrypted (AES-128) segments are
/// decrypted, and TS segments disguised as images are cleaned.
pub struct StreamDownloader {
    inner: Arc<Inner>,
}

/// Bytes that arrived since an instant.
struct Pace {
    since: Instant,
    bytes: u64,
}

impl Pace {
    fn start() -> Self {
        Self {
            since: Instant::now(),
            bytes: 0,
        }
    }

    /// Bytes per second, 0 when nothing came.
    fn rate(&self) -> u64 {
        let millis = u64::try_from(self.since.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.bytes.saturating_mul(1000) / millis.max(1)
    }
}

/// Counts a request on its server until it ends, however it ends.
struct Active<'a> {
    inner: &'a Inner,
    host: String,
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.inner.active.fetch_sub(1, Ordering::SeqCst);
        if let Some(c) = self.inner.lock().sources.get_mut(&self.host) {
            c.active -= 1;
        }
    }
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| url.to_owned())
}

fn storage(e: &io::Error) -> DownloadError {
    DownloadError::Storage(e.to_string())
}

impl StreamDownloader {
    pub fn new(
        client: HttpClient,
        media: Media,
        request: RequestOptions,
        sink: Arc<dyn Sink>,
        options: StreamOptions,
        hooks: StreamHooks,
    ) -> Self {
        let count = media.segments.len();
        let pool = options
            .pool
            .clone()
            .unwrap_or_else(|| ConnectionPool::new(usize::from(options.connections)));
        let resume = options.resume.clone().unwrap_or_default();
        let start_index = resume.segments.min(count);
        let skipped: Vec<usize> = resume.skipped.iter().copied().filter(|i| *i < start_index).collect();
        let mut failed: BTreeMap<usize, String> = resume
            .failed
            .into_iter()
            .filter(|(i, _)| (start_index..count).contains(i))
            .collect();
        let mut starts = vec![0.0; count];
        for i in 1..count {
            starts[i] = starts[i - 1] + media.segments[i - 1].duration;
        }
        let mut status = Vec::with_capacity(count);
        let mut sizes = vec![0; count];
        let mut stored = 0;
        for (i, size) in sizes.iter_mut().enumerate() {
            let file = segment_file(&options.segment_dir, i);
            status.push(if i < start_index {
                if skipped.contains(&i) {
                    SegmentStatus::Skipped
                } else {
                    SegmentStatus::Merged
                }
            } else if let Some(meta) = fs::metadata(&file).ok().filter(|m| m.is_file() && m.len() > 0) {
                *size = meta.len();
                stored += meta.len();
                failed.remove(&i);
                SegmentStatus::Done
            } else if failed.contains_key(&i) {
                SegmentStatus::Failed
            } else {
                SegmentStatus::Pending
            });
        }
        let now = Instant::now();
        let state = State {
            status,
            sizes,
            served_by: vec![None; count],
            failed,
            skipped,
            prefix: start_index,
            finished: false,
            last_progress: now,
            last_data: None,
            tried_alone_at: None,
            last_checkpoint: now,
            sources: BTreeMap::new(),
            queue: VecDeque::new(),
            joined: Vec::new(),
        };
        let written = if start_index > 0 { resume.bytes } else { 0 };
        Self {
            inner: Arc::new(Inner {
                client,
                media,
                request,
                options,
                sink,
                hooks,
                starts,
                state: Mutex::new(state),
                written: AtomicU64::new(written),
                stored: AtomicU64::new(stored),
                pending: AtomicI64::new(0),
                received: AtomicU64::new(0),
                active: AtomicUsize::new(0),
                merge_total: AtomicU64::new(0),
                merge_done: AtomicU64::new(0),
                keys: tokio::sync::Mutex::default(),
                joining: Mutex::new(false),
                pool,
            }),
        }
    }

    pub fn downloaded_bytes(&self) -> u64 {
        self.saved_bytes()
            .saturating_add_signed(self.inner.pending.load(Ordering::SeqCst))
    }

    /// Bytes that came over the network since this was made, parts asked for again included.
    pub fn received_bytes(&self) -> u64 {
        self.inner.received.load(Ordering::SeqCst)
    }

    /// Bytes on disk: in the main file and in segment files.
    pub fn saved_bytes(&self) -> u64 {
        self.inner.written.load(Ordering::SeqCst) + self.inner.stored.load(Ordering::SeqCst)
    }

    /// An estimate from the segments so far; `None` before the first one.
    pub fn total_bytes(&self) -> Option<u64> {
        let st = self.inner.lock();
        if st.finished {
            return Some(self.inner.written.load(Ordering::SeqCst));
        }
        let have = st
            .status
            .iter()
            .filter(|s| matches!(s, SegmentStatus::Done | SegmentStatus::Merged))
            .count() as u64;
        drop(st);
        if have == 0 {
            return None;
        }
        let estimate = self.saved_bytes() * self.inner.media.segments.len() as u64 / have;
        Some(estimate.max(self.downloaded_bytes() + 1))
    }

    pub fn connection_count(&self) -> usize {
        self.inner.active.load(Ordering::SeqCst)
    }

    pub fn server_connection_limit(&self) -> u16 {
        let gate = self.inner.main_gate();
        if gate.is_limited() { gate.limit() } else { 0 }
    }

    pub fn failed_count(&self) -> usize {
        self.inner.lock().failed.len()
    }

    /// The whole stream as one part, for the generic progress view.
    pub fn segment_infos(&self) -> Vec<SegmentInfo> {
        let total = self.total_bytes();
        let downloaded = self.downloaded_bytes();
        let gate = self.inner.main_gate();
        let waiting = gate.waiting_ms();
        let st = self.inner.lock();
        let active = !st.finished
            && st
                .status
                .iter()
                .any(|s| matches!(s, SegmentStatus::Pending | SegmentStatus::Downloading));
        let connected = self.inner.active.load(Ordering::SeqCst) > 0 || st.last_progress.elapsed() < RECEIVING_GRACE;
        let blocked = waiting > 0 && !connected;
        let complete = st.finished
            || st
                .status
                .iter()
                .all(|s| matches!(s, SegmentStatus::Done | SegmentStatus::Merged | SegmentStatus::Skipped));
        let end = if complete {
            Some(downloaded.saturating_sub(1))
        } else {
            total.map(|t| t.saturating_sub(1).max(downloaded))
        };
        vec![SegmentInfo {
            state: SegmentState {
                start: 0,
                end,
                position: downloaded,
            },
            active,
            connected,
            last_error: blocked.then(|| "Server request limit".to_owned()),
            retry_at: blocked.then(|| Instant::now() + Duration::from_millis(waiting)),
            worker: None,
            source: None,
        }]
    }

    /// The connections this download's tracks share.
    pub fn pool(&self) -> Arc<ConnectionPool> {
        Arc::clone(&self.inner.pool)
    }

    pub fn segment_count(&self) -> usize {
        self.inner.media.segments.len()
    }

    /// Segments downloaded so far, joined or not.
    pub fn segments_done(&self) -> usize {
        self.inner
            .lock()
            .status
            .iter()
            .filter(|s| matches!(s, SegmentStatus::Done | SegmentStatus::Merged))
            .count()
    }

    pub fn stream_segments(&self) -> Vec<StreamSegmentInfo> {
        let st = self.inner.lock();
        self.inner
            .media
            .segments
            .iter()
            .enumerate()
            .map(|(i, s)| StreamSegmentInfo {
                index: i,
                start: self.inner.starts[i],
                duration: s.duration,
                status: st.status[i],
                bytes: st.sizes[i],
                error: st.failed.get(&i).cloned(),
                source: st.served_by[i].clone(),
            })
            .collect()
    }

    /// Every server the segments come from, with what each delivered this session.
    pub fn sources(&self) -> Vec<StreamSourceInfo> {
        let bases = self.inner.bases();
        let st = self.inner.lock();
        let mut hosts: Vec<String> = bases.iter().map(|b| host_of(b)).collect();
        for host in st.sources.keys() {
            if !hosts.contains(host) {
                hosts.push(host.clone());
            }
        }
        hosts
            .into_iter()
            .map(|host| {
                let base = bases
                    .iter()
                    .find(|b| host_of(b) == host)
                    .cloned()
                    .unwrap_or_else(|| format!("https://{host}/"));
                let gate = (self.inner.options.gate_for)(&base);
                let c = st.sources.get(&host);
                StreamSourceInfo {
                    segments: c.map_or(0, |c| c.segments),
                    bytes: c.map_or(0, |c| c.bytes),
                    active: c.map_or(0, |c| c.active),
                    refused: c.map_or(0, |c| c.refused),
                    errors: c.map_or(0, |c| c.errors),
                    last_error: c.and_then(|c| c.last_error.clone()),
                    waiting: Duration::from_millis(gate.waiting_ms()),
                    limit: gate.limit(),
                    interval_ms: gate.interval_ms(),
                    host,
                }
            })
            .collect()
    }

    pub fn diagnosis(&self) -> Diagnosis {
        let (remaining, done) = {
            let st = self.inner.lock();
            let remaining = st
                .status
                .iter()
                .filter(|s| matches!(s, SegmentStatus::Pending | SegmentStatus::Downloading))
                .count();
            let done = st
                .status
                .iter()
                .filter(|s| matches!(s, SegmentStatus::Done | SegmentStatus::Merged))
                .count();
            (remaining, done as u64)
        };
        let bases = self.inner.bases();
        Diagnosis {
            remaining,
            average_segment: self.saved_bytes().checked_div(done).unwrap_or(0),
            active: self.connection_count(),
            interval_ms: bases
                .iter()
                .map(|b| (self.inner.options.gate_for)(b).interval_ms())
                .max()
                .unwrap_or(0),
            mirrors: bases
                .iter()
                .map(|b| {
                    (
                        host_of(b),
                        Duration::from_millis((self.inner.options.gate_for)(b).waiting_ms()),
                    )
                })
                .collect(),
        }
    }

    /// Bytes joined so far by `merge`, and how many it has to join.
    pub fn merge_progress(&self) -> (u64, u64) {
        let total = self.inner.merge_total.load(Ordering::SeqCst);
        let total = if total > 0 {
            total
        } else {
            self.inner.stored.load(Ordering::SeqCst)
        };
        (self.inner.merge_done.load(Ordering::SeqCst), total)
    }

    /// Downloads and joins; fails without joining when any segment couldn't be downloaded.
    pub async fn run(&self) -> Result<StreamProgress, DownloadError> {
        let missing = self.download().await?;
        if missing > 0 {
            return Err(DownloadError::Unknown(format!(
                "{missing} segments couldn't be downloaded"
            )));
        }
        self.merge().await
    }

    /// Downloads missing segments into their own files; returns how many couldn't be downloaded.
    pub async fn download(&self) -> Result<usize, DownloadError> {
        let inner = &self.inner;
        if !inner.media.end_list {
            return Err(DownloadError::Unknown("Live streams can't be downloaded yet".into()));
        }
        if inner.media.segments.is_empty() {
            return Err(DownloadError::Unknown("The playlist has no segments".into()));
        }
        fs::create_dir_all(&inner.options.segment_dir).map_err(|e| storage(&e))?;
        *inner.joining.lock().unwrap_or_else(PoisonError::into_inner) = false;
        if inner.lock().prefix == 0
            && let Some(init) = &inner.media.init
        {
            let file = inner.options.segment_dir.join(INIT);
            if !fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() > 0) {
                let data = inner.fetch(&init.url, init.range, None).await?;
                save(&file, &data)?;
            }
        }
        let queued = {
            let mut st = inner.lock();
            let retry = inner.options.retry.as_ref();
            let queue: Vec<usize> = (0..st.status.len())
                .filter(|i| match st.status[*i] {
                    SegmentStatus::Pending | SegmentStatus::Downloading => true,
                    SegmentStatus::Failed => retry.is_none_or(|r| r.contains(i)),
                    _ => false,
                })
                .collect();
            for i in &queue {
                st.failed.remove(i);
                st.status[*i] = SegmentStatus::Pending;
            }
            st.queue = queue.iter().copied().collect();
            st.last_checkpoint = Instant::now();
            queue.len()
        };
        let mut workers = JoinSet::new();
        for _ in 0..inner.options.connections.clamp(1, MAX_WORKERS) {
            let inner = Arc::clone(inner);
            workers.spawn(async move { inner.work().await });
        }
        let _checkpoint = CheckpointOnDrop(Arc::clone(inner));
        let mut failed_now = 0;
        let mut first_error = None;
        while let Some(joined) = workers.join_next().await {
            let (failed, error) =
                joined.map_err(|e| DownloadError::Unknown(format!("A connection stopped: {e}")))??;
            failed_now += failed;
            if first_error.is_none() {
                first_error = error;
            }
        }
        // When nothing at all came down, the trouble is the link, not single segments.
        let any_done = inner
            .lock()
            .status
            .iter()
            .any(|s| matches!(s, SegmentStatus::Done | SegmentStatus::Merged));
        if !any_done
            && queued > 3
            && failed_now == queued
            && let Some(error) = first_error
        {
            return Err(error);
        }
        Ok(inner.lock().failed.len())
    }

    /// Appends downloaded segments to the main file in order; failed ones are skipped.
    pub async fn merge(&self) -> Result<StreamProgress, DownloadError> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || inner.merge_blocking())
            .await
            .map_err(|e| DownloadError::Unknown(format!("Joining stopped: {e}")))?
    }
}

struct CheckpointOnDrop(Arc<Inner>);

impl Drop for CheckpointOnDrop {
    fn drop(&mut self) {
        self.0.checkpoint(true);
    }
}

fn signed(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

fn segment_file(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("{index:06}.seg"))
}

fn save(file: &Path, data: &[u8]) -> Result<(), DownloadError> {
    let tmp = file.with_extension("seg.tmp");
    fs::write(&tmp, data)
        .and_then(|()| fs::rename(&tmp, file))
        .map_err(|e| storage(&e))
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit(&self, event: &EngineEvent) {
        (self.hooks.on_event)(event);
    }

    fn bases(&self) -> Vec<String> {
        if self.media.mirrors.is_empty() {
            self.media.segments.first().map_or_default(|s| vec![s.url.clone()])
        } else {
            self.media.mirrors.clone()
        }
    }

    fn main_gate(&self) -> Arc<RateGate> {
        let base = self.bases().into_iter().next().unwrap_or_default();
        (self.options.gate_for)(&base)
    }

    fn progress(&self) -> StreamProgress {
        let st = self.lock();
        StreamProgress {
            segments: st.prefix,
            bytes: self.written.load(Ordering::SeqCst),
            skipped: st.skipped.clone(),
            failed: st.failed.clone(),
        }
    }

    fn checkpoint(&self, last: bool) {
        let mut closed = self.joining.lock().unwrap_or_else(PoisonError::into_inner);
        if !*closed {
            *closed = last;
            self.checkpoint_joined();
        }
    }

    /// A checkpoint while `joining` is held: the progress then matches the main file, and the segment files it
    /// covers can go.
    fn checkpoint_joined(&self) {
        let joined = {
            let mut st = self.lock();
            st.last_checkpoint = Instant::now();
            std::mem::take(&mut st.joined)
        };
        match self.sink.sync() {
            Ok(()) => {
                (self.hooks.on_checkpoint)(&self.progress());
                for f in joined {
                    let _ = fs::remove_file(f);
                }
            }
            Err(e) => {
                self.lock().joined.extend(joined);
                self.emit(&EngineEvent::CheckpointFailed(e.to_string()));
            }
        }
    }

    /// Appends the segments downloaded without a gap from the start to the main file, so little is left to join
    /// when the download ends. Does nothing while another connection is already at it; that one picks these up.
    fn join_ready(&self) -> Result<(), DownloadError> {
        let mut buffer = Vec::new();
        loop {
            let Ok(joining) = self.joining.try_lock() else {
                return Ok(());
            };
            if *joining || !self.can_join() {
                return Ok(());
            }
            let init = self.options.segment_dir.join(INIT);
            if buffer.is_empty() {
                buffer = vec![0; MERGE_BUFFER];
            }
            if self.lock().prefix == 0 && self.written.load(Ordering::SeqCst) == 0 && init.is_file() {
                self.append(&init, &mut buffer)?;
                self.lock().joined.push(init);
            }
            loop {
                let index = {
                    let st = self.lock();
                    match st.status.get(st.prefix) {
                        Some(SegmentStatus::Done) => st.prefix,
                        _ => break,
                    }
                };
                let file = segment_file(&self.options.segment_dir, index);
                self.append(&file, &mut buffer)?;
                let mut st = self.lock();
                self.stored.fetch_sub(st.sizes[index], Ordering::SeqCst);
                st.status[index] = SegmentStatus::Merged;
                st.prefix = index + 1;
                st.joined.push(file);
            }
            drop(joining);
            if !self.can_join() {
                return Ok(());
            }
        }
    }

    fn can_join(&self) -> bool {
        let st = self.lock();
        st.status.get(st.prefix) == Some(&SegmentStatus::Done)
    }

    fn checkpoint_due(&self) -> bool {
        self.lock().last_checkpoint.elapsed() >= self.options.checkpoint_interval
    }

    fn maybe_checkpoint(&self) {
        {
            let mut st = self.lock();
            if st.last_checkpoint.elapsed() < self.options.checkpoint_interval {
                return;
            }
            st.last_checkpoint = Instant::now();
        }
        self.checkpoint(false);
    }

    /// Joins and saves what is ready, away from the download threads since it waits for the disk.
    async fn tidy(self: &Arc<Self>) -> Result<(), DownloadError> {
        let early = self.options.join_early;
        let due = (early && self.can_join()) || self.checkpoint_due();
        if !due {
            return Ok(());
        }
        let inner = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            if early {
                inner.join_ready()?;
            }
            inner.maybe_checkpoint();
            // Other connections couldn't join while the checkpoint was made.
            if early { inner.join_ready() } else { Ok(()) }
        })
        .await
        .map_err(|e| DownloadError::Unknown(format!("Joining stopped: {e}")))?
    }

    /// One connection: takes segments until none are left. Returns how many failed and the first such error.
    async fn work(self: &Arc<Self>) -> Result<(usize, Option<DownloadError>), DownloadError> {
        let mut failed = 0;
        let mut first = None;
        loop {
            let Some(index) = self.lock().queue.pop_front() else {
                return Ok((failed, first));
            };
            if let Some(error) = self.fetch_segment(index).await? {
                failed += 1;
                first.get_or_insert(error);
            }
            self.tidy().await?;
        }
    }

    /// Downloads a segment into its own file. A permanent refusal marks it failed and is returned.
    async fn fetch_segment(&self, index: usize) -> Result<Option<DownloadError>, DownloadError> {
        self.lock().status[index] = SegmentStatus::Downloading;
        let segment = &self.media.segments[index];
        let raw = match self.fetch(&segment.url, segment.range, Some(index)).await {
            Ok(raw) => raw,
            Err(error @ DownloadError::Http { code, .. }) => {
                let mut st = self.lock();
                st.failed.insert(index, code.to_string());
                st.status[index] = SegmentStatus::Failed;
                return Ok(Some(error));
            }
            Err(error) => {
                self.lock().status[index] = SegmentStatus::Pending;
                return Err(error);
            }
        };
        self.pending.fetch_sub(signed(raw.len() as u64), Ordering::SeqCst);
        self.lock().last_progress = Instant::now();
        let plain = match &segment.key {
            Some(key) => self.decrypt(raw, key, segment.sequence).await?,
            None => raw,
        };
        let data = if self.media.is_ts() {
            crypto::strip_disguise(plain)
        } else {
            plain
        };
        save(&segment_file(&self.options.segment_dir, index), &data)?;
        self.stored.fetch_add(data.len() as u64, Ordering::SeqCst);
        let mut st = self.lock();
        st.sizes[index] = data.len() as u64;
        st.status[index] = SegmentStatus::Done;
        Ok(None)
    }

    async fn key_bytes(&self, key: &Key) -> Result<[u8; 16], DownloadError> {
        let uri = key
            .uri
            .as_ref()
            .ok_or_else(|| DownloadError::Unknown("The encryption key has no address".into()))?;
        let mut keys = self.keys.lock().await;
        if let Some(k) = keys.get(uri) {
            return Ok(*k);
        }
        let data = self.fetch(uri, None, None).await?;
        let k: [u8; 16] = data
            .as_slice()
            .try_into()
            .map_err(|_| DownloadError::Unknown(format!("Invalid encryption key ({} bytes)", data.len())))?;
        keys.insert(uri.clone(), k);
        Ok(k)
    }

    async fn decrypt(&self, data: Vec<u8>, key: &Key, sequence: u64) -> Result<Vec<u8>, DownloadError> {
        if key.method != "AES-128" {
            return Err(DownloadError::Unknown(format!(
                "{} encrypted (DRM) streams can't be downloaded",
                key.method
            )));
        }
        let secret = self.key_bytes(key).await?;
        let iv = key.iv.unwrap_or_else(|| crypto::sequence_iv(sequence));
        crypto::decrypt(&data, &secret, &iv, self.media.is_ts())
            .ok_or_else(|| DownloadError::Unknown(format!("Could not decrypt segment ({} bytes)", data.len())))
    }

    /// The mirror prefix an address belongs to.
    fn mirror_of(&self, url: &str) -> Option<&str> {
        self.media
            .mirrors
            .iter()
            .filter(|m| url.starts_with(m.as_str()))
            .max_by_key(|m| m.len())
            .map(String::as_str)
    }

    /// A segment on a banned mirror goes to a free one; when all are banned, to the one whose ban ends first.
    fn mirror_url(&self, url: &str, index: usize) -> String {
        let Some(own) = self.mirror_of(url) else {
            return url.to_owned();
        };
        if (self.options.gate_for)(url).waiting_ms() == 0 {
            return url.to_owned();
        }
        let path = &url[own.len()..];
        let others: Vec<&String> = self.media.mirrors.iter().filter(|m| m.as_str() != own).collect();
        if others.is_empty() {
            return url.to_owned();
        }
        let start = index % others.len();
        let rotated: Vec<String> = others[start..]
            .iter()
            .chain(&others[..start])
            .map(|m| format!("{m}{path}"))
            .collect();
        let waiting = |u: &String| (self.options.gate_for)(u).waiting_ms();
        rotated
            .iter()
            .find(|u| waiting(u) == 0)
            .cloned()
            .or_else(|| {
                rotated
                    .iter()
                    .chain(std::iter::once(&url.to_owned()))
                    .min_by_key(|u| waiting(u))
                    .cloned()
            })
            .unwrap_or_else(|| url.to_owned())
    }

    async fn wait_for_network(&self) {
        if let Some(network) = &self.options.network {
            let mut network = network.clone();
            let _ = network.wait_for(|ok| *ok).await;
        }
    }

    /// Fetches an address; `index` is the segment's, `None` for keys and the init segment (not gated).
    async fn fetch(
        &self,
        original: &str,
        range: Option<ByteRange>,
        index: Option<usize>,
    ) -> Result<Vec<u8>, DownloadError> {
        let mut attempt = 0;
        loop {
            self.wait_for_network().await;
            let url = index.map_or_else(|| original.to_owned(), |i| self.mirror_url(original, i));
            let gate = (self.options.gate_for)(&url);
            let host = host_of(&url);
            if index.is_some() && !self.media.mirrors.is_empty() && gate.take_recovered() {
                self.emit(&EngineEvent::MirrorRecovered { host: host.clone() });
            }
            let (permit, slot) = self.take_turn(&gate, index).await;
            self.active.fetch_add(1, Ordering::SeqCst);
            self.lock().sources.entry(host.clone()).or_default().active += 1;
            let guard = Active {
                inner: self,
                host: host.clone(),
            };
            let mut received = 0u64;
            let result = self.request(&url, range, &mut received, slot.as_ref(), attempt).await;
            let retry_in = match result {
                Ok(body) => {
                    if index.is_some() {
                        gate.succeeded();
                        if let Some(slot) = &slot {
                            slot.update(|s| s.parts += 1);
                        }
                    } else {
                        self.pending.fetch_sub(signed(received), Ordering::SeqCst);
                    }
                    let mut st = self.lock();
                    let counter = st.sources.entry(host.clone()).or_default();
                    counter.segments += 1;
                    counter.bytes += received;
                    if let Some(i) = index {
                        st.served_by[i] = Some(host);
                    }
                    drop(st);
                    drop(guard);
                    return Ok(body);
                }
                Err(error @ DownloadError::Network { .. }) => {
                    self.pending.fetch_sub(signed(received), Ordering::SeqCst);
                    let code = error.http_code();
                    let retry_after = match &error {
                        DownloadError::Network { retry_after, .. } => *retry_after,
                        _ => None,
                    };
                    let message = error.to_string();
                    self.lock().sources.entry(host.clone()).or_default().last_error = Some(message.clone());
                    if code == 429 || code == 503 {
                        let stalled = {
                            let mut st = self.lock();
                            st.sources.entry(host.clone()).or_default().refused += 1;
                            st.last_progress.elapsed() > self.options.give_up_after
                        };
                        if stalled {
                            return Err(error);
                        }
                        let wait = u64::try_from(retry_after.unwrap_or_default().as_millis()).unwrap_or(u64::MAX);
                        if let Some(wait) = gate.limited(wait) {
                            self.report_limit(&url, &gate, wait, message);
                        }
                        if index.is_some() && self.mirror_of(&url).is_some() {
                            Duration::ZERO
                        } else {
                            Duration::from_millis(500)
                        }
                    } else {
                        self.lock().sources.entry(host.clone()).or_default().errors += 1;
                        attempt += 1;
                        if attempt > self.options.max_retries {
                            return Err(error);
                        }
                        self.emit(&EngineEvent::SegmentRetry {
                            segment: index.unwrap_or(0) as u64,
                            message,
                            attempt,
                            max_attempts: self.options.max_retries,
                        });
                        let backoff = Duration::from_secs(1 << (attempt - 1).min(5)).min(Duration::from_secs(30));
                        backoff.max(retry_after.unwrap_or_default())
                    }
                }
                Err(error) => {
                    let mut st = self.lock();
                    let counter = st.sources.entry(host.clone()).or_default();
                    counter.errors += 1;
                    counter.last_error = Some(error.to_string());
                    return Err(error);
                }
            };
            drop(guard);
            drop(permit);
            drop(slot);
            tokio::time::sleep(retry_in).await;
        }
    }

    /// Waits for the server's request limit, then for a free connection; a segment waiting on a busy server holds
    /// no connection, so other tracks can use it.
    async fn take_turn<'g>(&self, gate: &'g RateGate, index: Option<usize>) -> (Option<GatePermit<'g>>, Option<Slot>) {
        let Some(i) = index else { return (None, None) };
        let permit = gate.acquire(self.gate_priority(i)).await;
        (Some(permit), self.pool.take(self.options.track, i).await)
    }

    /// Where segment `index` stands in its track, so tracks with many small segments aren't kept behind one with few
    /// large ones on a server they share.
    fn gate_priority(&self, index: usize) -> u64 {
        let count = self.media.segments.len().max(1) as u64;
        index as u64 * 1_000_000 / count
    }

    /// A place among the download's requests in flight, when its tracks share them.
    fn report_limit(&self, url: &str, gate: &RateGate, wait: u64, message: String) {
        let free: Vec<String> = if self.mirror_of(url).is_some() {
            self.media
                .mirrors
                .iter()
                .filter(|m| (self.options.gate_for)(m).waiting_ms() == 0)
                .map(|m| host_of(m))
                .collect()
        } else {
            Vec::new()
        };
        let retry_in = Duration::from_millis(wait);
        self.emit(&if free.is_empty() {
            EngineEvent::RequestLimit {
                interval: Duration::from_millis(gate.interval_ms()),
                connections: gate.limit(),
                retry_in,
                message,
            }
        } else {
            EngineEvent::MirrorLimited {
                host: host_of(url),
                retry_in,
                free,
                message,
            }
        });
    }

    /// Fails when a request quiet since `since` seems stuck rather than waiting with everyone else; `tries` failed
    /// before it.
    fn check_quiet(&self, since: Instant, waiting_reply: bool, tries: u32) -> Result<(), DownloadError> {
        // Under a speed limit silence says nothing.
        if self.options.throttles.iter().any(|t| t.rate() > 0) {
            return Ok(());
        }
        let now = Instant::now();
        let patience = &self.options.patience;
        let mut st = self.lock();
        let others = st
            .last_data
            .map_or(Duration::ZERO, |t| t.saturating_duration_since(since));
        let alone = !waiting_reply
            && st
                .tried_alone_at
                .is_none_or(|t| now.duration_since(t) >= patience.alone);
        if !patience.is_over(
            now.duration_since(since),
            others,
            alone,
            tries + u32::from(waiting_reply),
        ) {
            return Ok(());
        }
        if others.is_zero() {
            st.tried_alone_at = Some(now);
        }
        Err(DownloadError::network("The connection went quiet", NetCause::Timeout))
    }

    async fn request(
        &self,
        url: &str,
        range: Option<ByteRange>,
        received: &mut u64,
        slot: Option<&Slot>,
        tries: u32,
    ) -> Result<Vec<u8>, DownloadError> {
        let mut whole = Pace::start();
        let asked = range.map(|(first, last)| RangeRequest::closed(first, last));
        let (mut response, mut slice) = self.reply(&self.client, url, asked.as_ref(), tries).await?;
        let mut recent = Pace::start();
        let mut crawls = 0;
        let length = slice.left().or_else(|| response.content_length());
        if let Some(slot) = slot {
            slot.update(|s| s.expected = length);
        }
        let capacity = length.filter(|l| *l <= 64 << 20).unwrap_or(256 * 1024);
        let mut body = Vec::with_capacity(usize::try_from(capacity).unwrap_or(0));
        while !slice.is_full()
            && let Some(chunk) = self.next_chunk(&mut response, tries).await?
        {
            self.wait_for_network().await;
            for throttle in &self.options.throttles {
                throttle.acquire(chunk.len()).await;
            }
            let wanted = slice.take(&chunk);
            body.extend_from_slice(wanted);
            *received += wanted.len() as u64;
            self.lock().last_data = Some(Instant::now());
            self.pending.fetch_add(signed(wanted.len() as u64), Ordering::SeqCst);
            self.received.fetch_add(wanted.len() as u64, Ordering::SeqCst);
            if let Some(slot) = slot {
                slot.update(|s| {
                    s.received += wanted.len() as u64;
                    s.bytes += chunk.len() as u64;
                    s.last_data = Some(Instant::now());
                });
            }
            whole.bytes += chunk.len() as u64;
            recent.bytes += chunk.len() as u64;
            if recent.since.elapsed() < self.options.crawl_after {
                continue;
            }
            let rate = recent.rate();
            if let Some((first, last)) = range
                && response.status().as_u16() == PARTIAL
                && crawls < MOST_CRAWLS
                && self.crawls(url, slice.left(), rate)
            {
                crawls += 1;
                let rest = RangeRequest::closed(first + body.len() as u64, last);
                whole = Pace::start();
                if let Some(fresh) = self.ask_again(url, &rest, tries).await {
                    (response, slice) = fresh;
                    self.emit(&EngineEvent::SlowPartMoved { rate });
                }
            }
            if let Some(slot) = slot {
                slot.update(|s| s.rate = rate);
            }
            recent = Pace::start();
        }
        slice.end()?;
        if let Some(slot) = slot {
            slot.update(|s| s.rate = whole.rate());
        }
        Ok(body)
    }

    /// Sends a request and waits for the start of its answer.
    async fn reply(
        &self,
        client: &HttpClient,
        url: &str,
        range: Option<&RangeRequest>,
        tries: u32,
    ) -> Result<(Response, Slice), DownloadError> {
        let since = Instant::now();
        let request = client.get(url, &self.request, range);
        let mut send = std::pin::pin!(client.send(request));
        let response = loop {
            match tokio::time::timeout(LOOK_EVERY, send.as_mut()).await {
                Ok(response) => break response?,
                Err(_) => self.check_quiet(since, true, tries)?,
            }
        };
        if !response.status().is_success() {
            return Err(headers::error_from_response(response).await);
        }
        let slice = Slice::of(&response, range)?;
        Ok((response, slice))
    }

    /// Whether a reply with `left` bytes to come at `rate` is far slower than this download's connections can be.
    /// Under a speed limit, or on a server that limits requests, slowness says nothing.
    fn crawls(&self, url: &str, left: Option<u64>, rate: u64) -> bool {
        let gate = (self.options.gate_for)(url);
        let rate = rate.max(1);
        self.options.throttles.iter().all(|t| t.rate() == 0)
            && gate.interval_ms() == 0
            && gate.waiting_ms() == 0
            && left.is_some_and(|l| Duration::from_millis(l.saturating_mul(1000) / rate) >= self.options.crawl_after)
            && self.pool.fastest() / rate >= CRAWL_FACTOR
    }

    /// The rest of a crawling segment over a new connection. `None` when the server doesn't give it; the old reply then
    /// goes on.
    async fn ask_again(&self, url: &str, rest: &RangeRequest, tries: u32) -> Option<(Response, Slice)> {
        let client = self.client.with_new_connections().ok()?;
        let asked = self.reply(&client, url, Some(rest), tries);
        let fresh = tokio::time::timeout(self.options.patience.alone, asked)
            .await
            .ok()?
            .ok()?;
        (fresh.0.status().as_u16() == PARTIAL).then_some(fresh)
    }

    async fn next_chunk(&self, response: &mut Response, tries: u32) -> Result<Option<Bytes>, DownloadError> {
        let since = Instant::now();
        loop {
            match tokio::time::timeout(LOOK_EVERY, response.chunk()).await {
                Ok(chunk) => return chunk,
                Err(_) => self.check_quiet(since, false, tries)?,
            }
        }
    }

    fn append(&self, file: &Path, buffer: &mut [u8]) -> Result<(), DownloadError> {
        let mut input = fs::File::open(file).map_err(|e| storage(&e))?;
        loop {
            let n = input.read(buffer).map_err(|e| storage(&e))?;
            if n == 0 {
                return Ok(());
            }
            let at = self.written.load(Ordering::SeqCst);
            self.sink.write_at(at, &buffer[..n]).map_err(|e| storage(&e))?;
            self.written.fetch_add(n as u64, Ordering::SeqCst);
            self.merge_done.fetch_add(n as u64, Ordering::SeqCst);
        }
    }

    fn merge_blocking(&self) -> Result<StreamProgress, DownloadError> {
        let _joining = self.joining.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = &self.options.segment_dir;
        let init = dir.join(INIT);
        self.sink
            .truncate(self.written.load(Ordering::SeqCst))
            .map_err(|e| storage(&e))?;
        let with_init = self.lock().prefix == 0 && self.written.load(Ordering::SeqCst) == 0 && init.is_file();
        let init_len = if with_init {
            fs::metadata(&init).map_or(0, |m| m.len())
        } else {
            0
        };
        self.merge_done.store(0, Ordering::SeqCst);
        self.merge_total
            .store(self.stored.load(Ordering::SeqCst) + init_len, Ordering::SeqCst);
        let mut buffer = vec![0; MERGE_BUFFER];
        let result = (|| {
            if with_init {
                self.append(&init, &mut buffer)?;
                self.lock().joined.push(init.clone());
            }
            let (from, count) = (self.lock().prefix, self.media.segments.len());
            for i in from..count {
                let status = self.lock().status[i];
                match status {
                    SegmentStatus::Done => {
                        let file = segment_file(dir, i);
                        self.append(&file, &mut buffer)?;
                        let size = fs::metadata(&file).map_or(0, |m| m.len());
                        self.stored.fetch_sub(size, Ordering::SeqCst);
                        let mut st = self.lock();
                        st.joined.push(file);
                        st.status[i] = SegmentStatus::Merged;
                    }
                    SegmentStatus::Merged | SegmentStatus::Skipped => {}
                    _ => {
                        let mut st = self.lock();
                        st.skipped.push(i);
                        st.failed.remove(&i);
                        st.status[i] = SegmentStatus::Skipped;
                    }
                }
                let due = {
                    let mut st = self.lock();
                    st.prefix = i + 1;
                    st.last_checkpoint.elapsed() >= self.options.checkpoint_interval
                };
                if due {
                    self.checkpoint_joined();
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.checkpoint_joined();
            return Err(error);
        }
        self.lock().finished = true;
        self.checkpoint_joined();
        let _ = fs::remove_dir_all(dir);
        let skipped = self.lock().skipped.clone();
        if !skipped.is_empty() {
            let seconds: f64 = skipped.iter().map(|i| self.media.segments[*i].duration).sum();
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            self.emit(&EngineEvent::SegmentsSkipped {
                count: skipped.len(),
                seconds: seconds.round() as u64,
            });
        }
        Ok(StreamProgress {
            segments: self.media.segments.len(),
            bytes: self.written.load(Ordering::SeqCst),
            skipped,
            failed: BTreeMap::new(),
        })
    }
}
