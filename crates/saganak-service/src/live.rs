//! Recording live HLS broadcasts: every track is recorded until the user stops it, the broadcast ends or a time
//! limit is reached, then the tracks are merged like a normal stream.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use saganak_domain::download::{Download, Status};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_engine::Sink;
use saganak_net::DownloadError;
use saganak_stream::{LiveEnd, LiveProgress, LiveRecorder, Stream, Track};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::run::{Active, Run};
use crate::service::Inner;

/// A recording in progress: what each track has recorded, and the switch that ends it.
pub(crate) struct LiveRun {
    progress: Vec<Arc<LiveProgress>>,
    stop: watch::Sender<bool>,
}

impl LiveRun {
    pub fn bytes(&self) -> u64 {
        self.progress.iter().map(|p| p.bytes.load(Ordering::Relaxed)).sum()
    }

    /// The video track's recorded time.
    pub fn millis(&self) -> u64 {
        self.progress.first().map_or(0, |p| p.millis.load(Ordering::Relaxed))
    }

    pub fn tracks(&self) -> usize {
        self.progress.len()
    }

    /// Ends the recording; what was recorded is kept and saved.
    pub fn stop(&self) {
        self.stop.send_replace(true);
    }
}

impl Inner {
    pub(crate) async fn run_live(
        self: &Arc<Self>,
        run: &Arc<Run>,
        d: Download,
        mut stream: Stream,
        sink: Arc<dyn Sink>,
    ) -> Result<(), DownloadError> {
        stream.subtitles.clear();
        let base = self.working_base(&d);
        let needs_mux = stream.needs_mux() || d.output.needs_processing();
        let tracks: Vec<_> = stream.tracks().cloned().collect();
        let track_files: Vec<_> = if needs_mux {
            (0..tracks.len())
                .map(|i| Self::with_suffix(&base, &format!(".t{i}")))
                .collect()
        } else {
            Vec::new()
        };
        let sinks = if needs_mux {
            Self::track_sinks(&track_files)?
        } else {
            vec![sink]
        };
        let (stop, stopped) = watch::channel(false);
        let progress: Vec<Arc<LiveProgress>> = tracks.iter().map(|_| Arc::default()).collect();
        let live = Arc::new(LiveRun {
            progress: progress.clone(),
            stop,
        });
        run.begin(&d.url, Active::Live(Arc::clone(&live)));
        self.set_status(&d, Status::Downloading);
        self.log.say(
            LogLevel::Info,
            LogCategory::Http,
            Some(&d),
            "log_live_started",
            &[],
            None,
        );
        let ticker = self.live_ticker_for(run);
        let mut jobs = self.record_tracks(run, &d, &tracks, &sinks, &live, &stopped);
        let mut end = LiveEnd::Stopped;
        let mut error = None;
        while let Some(joined) = jobs.join_next().await {
            match joined.map_err(|e| DownloadError::Unknown(e.to_string()))? {
                Ok(e) if live.progress.len() == 1 || e != LiveEnd::Stopped => end = e,
                Ok(_) => {}
                Err(e) => error = error.or(Some(e)),
            }
        }
        drop(ticker);
        self.publish_live(run);
        run.end_session();
        let recorded = live.bytes();
        if recorded == 0 {
            return Err(error.unwrap_or_else(|| DownloadError::Unknown("Nothing was recorded".into())));
        }
        self.log_live_end(&d, &live, end, error.as_ref());
        run.lock().active = None;
        let video_bytes = progress[0].bytes.load(Ordering::Relaxed);
        drop(sinks);
        let size = if needs_mux {
            let direct = d
                .part_ref
                .as_deref()
                .and_then(|p| self.storage.local_path(p))
                .is_some_and(|p| p.is_file());
            let merge = Arc::new(self.merge_tracker(&d, &stream, needs_mux, direct));
            run.lock().merge = Some(Arc::clone(&merge));
            self.set_status(&d, Status::Merging);
            self.mux(run, &d, &stream, &track_files, &merge, direct).await?.0
        } else {
            video_bytes
        };
        self.finish(run, d, size).await
    }

    fn record_tracks(
        self: &Arc<Self>,
        run: &Arc<Run>,
        d: &Download,
        tracks: &[Track],
        sinks: &[Arc<dyn Sink>],
        live: &Arc<LiveRun>,
        stopped: &watch::Receiver<bool>,
    ) -> JoinSet<Result<LiveEnd, DownloadError>> {
        let (network, gate) = self.network_gate(run);
        run.lock().network_gate = Some(gate);
        let limit = d
            .output
            .clip
            .filter(|c| c.start_ms == 0 && c.end_ms > 0)
            .map(|c| Duration::from_millis(c.end_ms));
        let mut jobs = JoinSet::new();
        for (i, track) in tracks.iter().enumerate() {
            let recorder = LiveRecorder {
                client: self.client(),
                url: track.url.clone(),
                request: d.options.clone(),
                sink: Arc::clone(&sinks[i]),
                progress: Arc::clone(&live.progress[i]),
                throttles: vec![Arc::clone(&run.throttle), Arc::clone(&self.global_throttle)],
                limit,
                network: Some(network.clone()),
            };
            let (stopped, live) = (stopped.clone(), Arc::clone(live));
            jobs.spawn(async move {
                let end = recorder.record(stopped).await;
                live.stop();
                end
            });
        }
        jobs
    }

    fn log_live_end(&self, d: &Download, live: &LiveRun, end: LiveEnd, error: Option<&DownloadError>) {
        let length = self.log.duration(live.millis() / 1000);
        let key = match (error, end) {
            (Some(_), _) => "log_live_broken",
            (None, LiveEnd::Ended) => "log_live_ended",
            (None, LiveEnd::Limit) => "log_live_limit",
            (None, LiveEnd::Stopped) => "log_live_stopped",
        };
        self.log.say(
            LogLevel::Info,
            LogCategory::Http,
            Some(d),
            key,
            &[&length],
            error.map(ToString::to_string).as_deref(),
        );
    }
}
