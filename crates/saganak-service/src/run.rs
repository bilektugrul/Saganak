use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use saganak_domain::download::DownloadId;
use saganak_engine::{SegmentInfo, SegmentedDownloader, SlowdownDetector, SpeedMeter, Throttle, eta_seconds, now_ms};
use saganak_stream::{Stream, StreamDownloader, StreamSegmentInfo, StreamSourceInfo};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::events::{MergeProgress, MergeStage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopReason {
    UserPause,
    /// Android's foreground time ran out.
    SystemTimeout,
    /// The system won't keep the download running in the background.
    Background,
    /// Being deleted or restarted: nothing is recorded.
    Discard,
    /// The app is closing: progress is kept and the next start decides.
    Shutdown,
}

/// A track on the stream management screen: the video, or an audio track.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamTrackView {
    pub audio: bool,
    pub name: Option<String>,
    pub language: Option<String>,
    pub segments: Vec<StreamSegmentInfo>,
    pub sources: Vec<StreamSourceInfo>,
}

pub(crate) struct StreamTracks {
    pub stream: Stream,
    pub downloaders: Vec<Arc<StreamDownloader>>,
}

impl StreamTracks {
    pub fn view(&self) -> Vec<StreamTrackView> {
        self.stream
            .tracks()
            .zip(&self.downloaders)
            .enumerate()
            .map(|(i, (t, d))| StreamTrackView {
                audio: i > 0,
                name: t.name.clone(),
                language: t.language.clone(),
                segments: d.stream_segments(),
                sources: d.sources(),
            })
            .collect()
    }
}

/// What is downloading now: one file, or a stream's tracks.
#[derive(Clone)]
pub(crate) enum Active {
    File(Arc<SegmentedDownloader>),
    Stream(Arc<StreamTracks>),
    Zip(Arc<crate::zip::ZipProgress>),
    Live(Arc<crate::live::LiveRun>),
    #[cfg(feature = "torrent")]
    Torrent(Arc<crate::torrent::run::TorrentProgress>),
}

impl Active {
    pub fn downloaded(&self) -> u64 {
        match self {
            Self::File(d) => d.downloaded_bytes(),
            Self::Stream(s) => s.downloaders.iter().map(|d| d.downloaded_bytes()).sum(),
            Self::Zip(z) => z.downloaded.load(std::sync::atomic::Ordering::Relaxed),
            Self::Live(l) => l.bytes(),
            #[cfg(feature = "torrent")]
            Self::Torrent(t) => {
                t.have.load(std::sync::atomic::Ordering::Relaxed)
                    + t.arriving.load(std::sync::atomic::Ordering::Relaxed)
            }
        }
    }

    /// What the traffic is counted from; unlike `downloaded` it doesn't move while a stream's parts are joined.
    pub fn moved(&self) -> u64 {
        match self {
            Self::Stream(s) => s.downloaders.iter().map(|d| d.received_bytes()).sum(),
            _ => self.downloaded(),
        }
    }

    pub fn total(&self) -> Option<u64> {
        match self {
            Self::File(d) => d.total_bytes(),
            Self::Stream(s) => s.downloaders.iter().map(|d| d.total_bytes()).sum(),
            Self::Zip(z) => Some(z.total),
            Self::Live(_) => None,
            #[cfg(feature = "torrent")]
            Self::Torrent(t) => Some(t.total.load(std::sync::atomic::Ordering::Relaxed)),
        }
    }

    pub fn connections(&self) -> usize {
        match self {
            Self::File(d) => d.connection_count(),
            Self::Stream(s) => s.downloaders.iter().map(|d| d.connection_count()).sum(),
            Self::Zip(_) => 1,
            Self::Live(l) => l.tracks(),
            #[cfg(feature = "torrent")]
            Self::Torrent(t) => t.peers.load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    pub fn server_limit(&self) -> usize {
        match self {
            Self::File(d) => d.server_connection_limit(),
            Self::Stream(s) => s
                .downloaders
                .iter()
                .map(|d| usize::from(d.server_connection_limit()))
                .max()
                .unwrap_or(0),
            Self::Zip(_) | Self::Live(_) => 0,
            #[cfg(feature = "torrent")]
            Self::Torrent(_) => 0,
        }
    }

    pub fn range_throttled(&self) -> bool {
        matches!(self, Self::File(d) if d.range_throttled())
    }

    /// Whether its traffic reaches the statistics with the engine's snapshots, as a torrent's does.
    pub fn counted_by_engine(&self) -> bool {
        match self {
            Self::File(_) | Self::Stream(_) | Self::Zip(_) | Self::Live(_) => false,
            #[cfg(feature = "torrent")]
            Self::Torrent(_) => true,
        }
    }

    /// Parts, keyed for the per-connection speed meters.
    pub fn infos(&self) -> Vec<(u64, SegmentInfo)> {
        match self {
            Self::File(d) => {
                let mut infos = d.segment_infos();
                infos.sort_by_key(|i| i.state.start);
                infos.into_iter().map(|i| (i.state.start, i)).collect()
            }
            Self::Stream(s) => s
                .downloaders
                .iter()
                .flat_map(|d| d.segment_infos())
                .enumerate()
                .map(|(i, info)| (i as u64, info))
                .collect(),
            Self::Zip(_) | Self::Live(_) => Vec::new(),
            #[cfg(feature = "torrent")]
            Self::Torrent(_) => Vec::new(),
        }
    }
}

struct MergeState {
    stage: MergeStage,
    done: u64,
    total: u64,
    output_bytes: u64,
    factor: f64,
    meter: SpeedMeter,
}

/// Follows a stream on its way to a single file, through its stages.
pub(crate) struct MergeTracker {
    pub stages: Vec<MergeStage>,
    audio_tracks: usize,
    subtitles: usize,
    started: Instant,
    state: Mutex<MergeState>,
}

impl MergeTracker {
    pub fn new(stages: Vec<MergeStage>, audio_tracks: usize, subtitles: usize) -> Self {
        let state = MergeState {
            stage: MergeStage::Joining,
            done: 0,
            total: 0,
            output_bytes: 0,
            factor: 0.0,
            meter: SpeedMeter::default(),
        };
        Self {
            stages,
            audio_tracks,
            subtitles,
            started: Instant::now(),
            state: Mutex::new(state),
        }
    }

    fn lock(&self) -> MutexGuard<'_, MergeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn stage(&self) -> MergeStage {
        self.lock().stage
    }

    pub fn enter(&self, stage: MergeStage, total: u64) {
        let mut s = self.lock();
        *s = MergeState {
            stage,
            done: 0,
            total,
            output_bytes: 0,
            factor: 0.0,
            meter: SpeedMeter::default(),
        };
    }

    pub fn set(&self, done: u64, total: u64) {
        let mut s = self.lock();
        s.done = done;
        s.total = total;
    }

    pub fn set_done(&self, done: u64) {
        self.lock().done = done;
    }

    pub fn muxed(&self, done_ms: u64, output_bytes: u64, factor: f64) {
        let mut s = self.lock();
        s.done = done_ms;
        s.output_bytes = output_bytes;
        s.factor = factor;
    }

    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    pub fn snapshot(&self) -> MergeProgress {
        let mut s = self.lock();
        let muxing = s.stage == MergeStage::Muxing;
        let measured = if muxing { s.output_bytes } else { s.done };
        let speed = s.meter.sample(measured, u64::try_from(now_ms()).unwrap_or(0));
        let left = s.total.saturating_sub(s.done);
        let eta = if s.total == 0 {
            None
        } else if muxing {
            (s.factor > 0.0).then(|| (left as f64 / 1000.0 / s.factor) as u64)
        } else {
            eta_seconds(Some(left), speed)
        };
        MergeProgress {
            stage: s.stage,
            stages: self.stages.clone(),
            done: s.done,
            total: s.total,
            speed,
            eta,
            elapsed_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            output_bytes: s.output_bytes,
            factor: s.factor,
            audio_tracks: self.audio_tracks,
            subtitles: self.subtitles,
        }
    }
}

pub(crate) struct RunState {
    pub active: Option<Active>,
    pub meter: SpeedMeter,
    pub slowdown: SlowdownDetector,
    pub history: VecDeque<u64>,
    pub thread_meters: HashMap<u64, SpeedMeter>,
    pub connection_meters: HashMap<u64, SpeedMeter>,
    pub source_meters: Vec<SpeedMeter>,
    /// Checks of extra sources under way.
    pub mirror_checks: Vec<AbortOnDrop>,
    /// Extra sources in use.
    pub mirrors: Vec<String>,
    pub url: String,
    pub last_moved: u64,
    pub base_active_ms: u64,
    pub session_start: Option<Instant>,
    /// The clock is held although something is active: the network is away, or a torrent is being checked.
    pub waiting: bool,
    pub merge: Option<Arc<MergeTracker>>,
    /// Keeps a stream's network watcher alive while its tracks download.
    pub network_gate: Option<AbortOnDrop>,
}

/// A download that is running: its stop signal, its speed limit and what the live view needs.
pub(crate) struct Run {
    pub id: DownloadId,
    pub throttle: Arc<Throttle>,
    stop: watch::Sender<Option<StopReason>>,
    finished: watch::Sender<bool>,
    state: Mutex<RunState>,
}

impl Run {
    /// `active_ms` is the time spent downloading in earlier runs.
    pub fn new(id: DownloadId, active_ms: u64) -> Self {
        Self {
            id,
            throttle: Arc::new(Throttle::new(0)),
            stop: watch::Sender::new(None),
            finished: watch::Sender::new(false),
            state: Mutex::new(RunState {
                active: None,
                meter: SpeedMeter::default(),
                slowdown: SlowdownDetector::default(),
                history: VecDeque::new(),
                thread_meters: HashMap::new(),
                connection_meters: HashMap::new(),
                source_meters: Vec::new(),
                mirror_checks: Vec::new(),
                mirrors: Vec::new(),
                url: String::new(),
                last_moved: 0,
                base_active_ms: active_ms,
                session_start: None,
                waiting: false,
                merge: None,
                network_gate: None,
            }),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, RunState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn active(&self) -> Option<Active> {
        self.lock().active.clone()
    }

    /// Asks the download to stop; the first reason wins.
    pub fn stop(&self, reason: StopReason) {
        self.stop.send_if_modified(|r| {
            if r.is_none() {
                *r = Some(reason);
                true
            } else {
                false
            }
        });
    }

    pub fn stop_reason(&self) -> Option<StopReason> {
        *self.stop.borrow()
    }

    pub async fn stopped(&self) {
        let mut rx = self.stop.subscribe();
        loop {
            if rx.borrow_and_update().is_some() {
                return;
            }
            if rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    pub fn mark_finished(&self) {
        self.finished.send_replace(true);
    }

    pub async fn wait_finished(&self) {
        let mut rx = self.finished.subscribe();
        loop {
            if *rx.borrow_and_update() {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    /// Time spent downloading, pauses not counted.
    pub fn active_ms(&self) -> u64 {
        let s = self.lock();
        s.base_active_ms
            + s.session_start
                .map_or(0, |t| u64::try_from(t.elapsed().as_millis()).unwrap_or(0))
    }

    pub fn begin(&self, url: &str, active: Active) {
        let moved = active.moved();
        let mut s = self.lock();
        s.active = Some(active);
        s.meter.reset();
        s.slowdown.reset();
        url.clone_into(&mut s.url);
        s.last_moved = moved;
        s.session_start = (!s.waiting).then(Instant::now);
    }

    /// Runs or holds the clock of the time spent downloading.
    pub fn count_time(&self, counting: bool) {
        let mut s = self.lock();
        s.waiting = !counting;
        if counting {
            if s.active.is_some() && s.session_start.is_none() {
                s.session_start = Some(Instant::now());
            }
        } else if let Some(since) = s.session_start.take() {
            s.base_active_ms += u64::try_from(since.elapsed().as_millis()).unwrap_or(0);
        }
    }

    /// Ends the timed session and returns the time spent so far.
    pub fn end_session(&self) -> u64 {
        self.count_time(false);
        let mut s = self.lock();
        s.waiting = false;
        s.network_gate = None;
        s.base_active_ms
    }
}

/// Ends the checks of extra sources with the download they are for.
pub(crate) struct EndMirrorChecks(pub Arc<Run>);

impl Drop for EndMirrorChecks {
    fn drop(&mut self) {
        let checks = std::mem::take(&mut self.0.lock().mirror_checks);
        drop(checks);
    }
}

/// Stops a background task when it goes out of scope, however the scope ends.
pub(crate) struct AbortOnDrop(pub JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;
    use std::thread::sleep;
    use std::time::Duration;

    use super::*;
    use crate::zip::ZipProgress;

    fn begin(run: &Run) {
        run.begin(
            "https://a.com/f",
            Active::Zip(Arc::new(ZipProgress {
                downloaded: AtomicU64::new(0),
                total: 1,
            })),
        );
    }

    #[test]
    fn only_counted_time_is_download_time() {
        let run = Run::new(DownloadId(1), 5000);
        assert_eq!(run.active_ms(), 5000, "earlier runs count before this one begins");
        begin(&run);
        sleep(Duration::from_millis(30));
        run.count_time(false);
        let held = run.active_ms();
        assert!(held >= 5020, "{held}");
        sleep(Duration::from_millis(30));
        run.count_time(false);
        assert_eq!(run.active_ms(), held);
        run.count_time(true);
        sleep(Duration::from_millis(30));
        let ended = run.end_session();
        assert!(ended >= held + 20, "{ended} after {held}");
        sleep(Duration::from_millis(30));
        assert_eq!(run.end_session(), ended);
    }

    #[test]
    fn a_download_that_begins_without_network_is_not_timed_yet() {
        let run = Run::new(DownloadId(1), 0);
        run.count_time(false);
        begin(&run);
        sleep(Duration::from_millis(30));
        assert_eq!(run.active_ms(), 0);
        run.count_time(true);
        sleep(Duration::from_millis(30));
        assert!(run.active_ms() >= 20);
    }
}
