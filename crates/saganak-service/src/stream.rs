//! HLS and DASH downloads: every track's segments join into its own file; tracks that come separately are merged
//! into one MP4 with ffmpeg.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::output::Container;
use saganak_engine::{EngineEvent, FileSink, MemorySink, Sink};
use saganak_media::{Faststart, Input, Source};
use saganak_net::DownloadError;
use saganak_stream::{
    ConnectionPool, GateFor, Stream, StreamDownloader, StreamHooks, StreamOptions, StreamProgress, fetch_subtitle,
};
use tokio::task::JoinSet;

use crate::events::MergeStage;
use crate::job::{clip_stream, storage_error};
use crate::output::OutputJob;
use crate::run::{Active, MergeTracker, Run, StreamTrackView, StreamTracks};
use crate::service::{Inner, StreamOrder, lock, stream_choice};

const MAX_TRACKS: usize = 16;

impl Inner {
    /// Where a stream's working files go: next to the partial file, or in the cache when that isn't a local file.
    pub fn working_base(&self, d: &Download) -> PathBuf {
        let local = d.part_ref.as_deref().and_then(|p| self.storage.local_path(p));
        match local {
            Some(part) if part.parent().is_some_and(Path::is_dir) => part,
            _ => self.platform.cache_dir().join("hls").join(d.id.to_string()),
        }
    }

    pub(crate) fn with_suffix(base: &Path, suffix: &str) -> PathBuf {
        let mut name = base.file_name().unwrap_or_default().to_os_string();
        name.push(suffix);
        base.with_file_name(name)
    }

    pub fn delete_working_files(&self, d: &Download) {
        lock(&self.stream_views).remove(&d.id);
        if d.part_ref.is_none() {
            return;
        }
        let base = self.working_base(d);
        for i in 0..MAX_TRACKS {
            let _ = std::fs::remove_dir_all(Self::with_suffix(&base, &format!(".s{i}")));
            let _ = std::fs::remove_file(Self::with_suffix(&base, &format!(".t{i}")));
            for ext in ["vtt", "srt"] {
                let _ = std::fs::remove_file(Self::with_suffix(&base, &format!(".sub{i}.{ext}")));
            }
        }
    }

    pub async fn run_stream(
        self: &Arc<Self>,
        run: &Arc<Run>,
        d: Download,
        stream: Stream,
        sink: Arc<dyn Sink>,
    ) -> Result<(), DownloadError> {
        let order = lock(&self.stream_orders).remove(&d.id);
        lock(&self.stream_views).remove(&d.id);
        let base = self.working_base(&d);
        let needs_mux = stream.needs_mux() || d.output.needs_processing();
        let count = stream.tracks().count();
        let track_files: Vec<PathBuf> = if needs_mux {
            (0..count)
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
        let downloaders = self.track_downloaders(run, &d, &stream, &sinks, &base, order.as_ref());
        let views = Arc::new(StreamTracks {
            stream: stream.clone(),
            downloaders: downloaders.clone(),
        });
        run.begin(&d.url, Active::Stream(Arc::clone(&views)));
        self.set_status(&d, Status::Downloading);
        let ticker = self.live_ticker_for(run);
        let missing = Self::download_tracks(&downloaders).await?;
        if missing > 0 && !order.as_ref().is_some_and(|o| o.merge) {
            lock(&self.stream_views).insert(d.id, views);
            self.to_review(run, &d, missing);
            return Ok(());
        }
        let direct = d
            .part_ref
            .as_deref()
            .and_then(|p| self.storage.local_path(p))
            .is_some_and(|p| p.is_file());
        let merge = Arc::new(self.merge_tracker(&d, &stream, needs_mux, direct));
        run.lock().merge = Some(Arc::clone(&merge));
        self.set_status(&d, Status::Merging);
        let joins: Vec<_> = downloaders
            .iter()
            .map(|dl| {
                let dl = Arc::clone(dl);
                tokio::spawn(async move { dl.merge().await })
            })
            .collect();
        for join in joins {
            join.await
                .map_err(|e| DownloadError::Unknown(format!("Joining stopped: {e}")))??;
        }
        drop(ticker);
        self.publish_live(run);
        let joined: u64 = downloaders.iter().map(|d| d.saved_bytes()).sum();
        run.lock().active = None;
        drop((views, downloaders, sinks));
        let (size, beside) = if needs_mux {
            self.mux(run, &d, &stream, &track_files, &merge, direct).await?
        } else {
            (joined, Vec::new())
        };
        let id = d.id;
        self.finish(run, d, size).await?;
        self.place_subtitles(id, &beside);
        Ok(())
    }

    pub(crate) fn track_sinks(files: &[PathBuf]) -> Result<Vec<Arc<dyn Sink>>, DownloadError> {
        files
            .iter()
            .map(|f| -> Result<Arc<dyn Sink>, DownloadError> {
                if let Some(parent) = f.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| storage_error(&e))?;
                }
                Ok(Arc::new(FileSink::open(f, None).map_err(|e| storage_error(&e))?))
            })
            .collect()
    }

    /// One downloader per track, sharing a request gate per host and saving the progress of all tracks together.
    fn track_downloaders(
        self: &Arc<Self>,
        run: &Arc<Run>,
        d: &Download,
        stream: &Stream,
        sinks: &[Arc<dyn Sink>],
        base: &Path,
        order: Option<&StreamOrder>,
    ) -> Vec<Arc<StreamDownloader>> {
        let tracks: Vec<_> = stream.tracks().cloned().collect();
        let saved = d
            .progress_state
            .as_deref()
            .and_then(StreamProgress::decode_all)
            .filter(|s| s.len() == tracks.len());
        let progress = Arc::new(Mutex::new(
            saved
                .clone()
                .unwrap_or_else(|| vec![StreamProgress::default(); tracks.len()]),
        ));
        let connections = d.connections.clamp(1, 16);
        let playlist = d.request_url().to_owned();
        let max_gate = u16::try_from((usize::from(connections) * tracks.len()).min(32)).unwrap_or(32);
        let gate_for: GateFor = {
            let (inner, playlist) = (Arc::clone(self), playlist.clone());
            Arc::new(move |url: &str| inner.hosts.rate_gate(url, &playlist, max_gate))
        };
        let gate = gate_for(
            stream
                .video
                .media
                .segments
                .first()
                .map_or(playlist.as_str(), |s| s.url.as_str()),
        );
        let (network, gate_task) = self.network_gate(run);
        run.lock().network_gate = Some(gate_task);
        let all: Arc<OnceLock<Vec<Arc<StreamDownloader>>>> = Arc::default();
        let pool = ConnectionPool::new(usize::from(connections.max(1)));
        let downloaders: Vec<Arc<StreamDownloader>> = tracks
            .iter()
            .enumerate()
            .map(|(i, track)| {
                let options = StreamOptions {
                    resume: saved.as_ref().map(|s| s[i].clone()),
                    retry: order.map(|o| {
                        if o.merge {
                            BTreeSet::new()
                        } else {
                            o.retry.get(&i).cloned().unwrap_or_default()
                        }
                    }),
                    throttles: vec![Arc::clone(&run.throttle), Arc::clone(&self.global_throttle)],
                    network: Some(network.clone()),
                    gate_for: Arc::clone(&gate_for),
                    pool: Some(Arc::clone(&pool)),
                    track: i,
                    join_early: self.settings().join_while_downloading,
                    ..StreamOptions::new(connections, Self::with_suffix(base, &format!(".s{i}")))
                };
                let hooks = self.track_hooks(run, d, i, &progress, &all);
                Arc::new(StreamDownloader::new(
                    self.client(),
                    track.media.clone(),
                    d.options.clone(),
                    Arc::clone(&sinks[i]),
                    options,
                    hooks,
                ))
            })
            .collect();
        let _ = all.set(downloaders.clone());
        let used = usize::from(connections).min(usize::from(gate.limit()));
        self.log.say(
            LogLevel::Info,
            LogCategory::Connection,
            Some(d),
            "log_connections",
            &[&used],
            None,
        );
        let waiting = gate.waiting_ms();
        if waiting > 0 {
            let wait = self.log.duration(waiting / 1000);
            self.log.say(
                LogLevel::Warn,
                LogCategory::Connection,
                Some(d),
                "log_request_wait",
                &[&wait],
                None,
            );
        }
        downloaders
    }

    fn track_hooks(
        self: &Arc<Self>,
        run: &Arc<Run>,
        d: &Download,
        index: usize,
        progress: &Arc<Mutex<Vec<StreamProgress>>>,
        all: &Arc<OnceLock<Vec<Arc<StreamDownloader>>>>,
    ) -> StreamHooks {
        let (inner, run, progress, all, id) = (
            Arc::clone(self),
            Arc::clone(run),
            Arc::clone(progress),
            Arc::clone(all),
            d.id,
        );
        let (inner_e, item) = (Arc::clone(self), d.clone());
        StreamHooks {
            on_checkpoint: Box::new(move |p: &StreamProgress| {
                let list = {
                    let mut list = lock(&progress);
                    list[index] = p.clone();
                    list.clone()
                };
                let (downloaded, estimate) = all.get().map_or_else(
                    || (list.iter().map(|p| p.bytes).sum(), None),
                    |ds| {
                        (
                            ds.iter().map(|d| d.saved_bytes()).sum(),
                            ds.iter().map(|d| d.total_bytes()).sum(),
                        )
                    },
                );
                inner.repo.save_progress(
                    id,
                    downloaded,
                    Some(StreamProgress::encode_all(&list)),
                    estimate,
                    run.active_ms(),
                );
            }),
            on_event: Box::new(move |e: &EngineEvent| inner_e.on_engine_event(&item, e)),
        }
    }

    /// Downloads all tracks at once; returns how many segments couldn't be downloaded.
    async fn download_tracks(downloaders: &[Arc<StreamDownloader>]) -> Result<usize, DownloadError> {
        let mut jobs = JoinSet::new();
        for dl in downloaders {
            let dl = Arc::clone(dl);
            jobs.spawn(async move { dl.download().await });
        }
        let mut missing = 0;
        while let Some(joined) = jobs.join_next().await {
            missing += joined.map_err(|e| DownloadError::Unknown(e.to_string()))??;
        }
        Ok(missing)
    }

    fn to_review(&self, run: &Run, d: &Download, missing: usize) {
        self.publish_live(run);
        run.lock().network_gate = None;
        let active = run.active_ms();
        let Some(waiting) = self.repo.update(d.id, |d| {
            d.status = Status::Review;
            d.failure = None;
            d.active_ms = active;
        }) else {
            return;
        };
        self.log.say(
            LogLevel::Warn,
            LogCategory::Http,
            Some(&waiting),
            "log_stream_review",
            &[&missing],
            None,
        );
        self.notifier.review_needed(&waiting, missing);
    }

    pub(crate) fn merge_tracker(&self, d: &Download, stream: &Stream, needs_mux: bool, direct: bool) -> MergeTracker {
        let mut stages = vec![MergeStage::Joining];
        if needs_mux {
            if !stream.subtitles.is_empty() {
                stages.push(MergeStage::Subtitles);
            }
            stages.push(MergeStage::Muxing);
            if self.settings().web_ready_video && d.output.container.is_none_or(|c| c == Container::Mp4) {
                stages.push(MergeStage::Finalizing);
            }
            if !direct {
                stages.push(MergeStage::Saving);
            }
        }
        MergeTracker::new(
            stages,
            stream.audio.len(),
            if needs_mux { stream.subtitles.len() } else { 0 },
        )
    }

    pub(crate) fn live_ticker_for(self: &Arc<Self>, run: &Arc<Run>) -> crate::run::AbortOnDrop {
        let (inner, run) = (Arc::clone(self), Arc::clone(run));
        crate::run::AbortOnDrop(tokio::spawn(async move {
            loop {
                inner.publish_live(&run);
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
        }))
    }

    /// Downloads the subtitles to embed; one that fails is skipped and logged.
    async fn fetch_subtitles(&self, d: &Download, stream: &Stream, base: &Path) -> Vec<Input> {
        let mut inputs = Vec::new();
        for (i, s) in stream.subtitles.iter().enumerate() {
            match fetch_subtitle(&self.client(), s, &d.options, base, i).await {
                Ok(file) => inputs.push(Input {
                    file,
                    name: s.label.clone(),
                    language: s.language.clone(),
                }),
                Err(e) => {
                    let name = s.label.as_deref().unwrap_or(&s.url);
                    self.log.say(
                        LogLevel::Warn,
                        LogCategory::Storage,
                        Some(d),
                        "log_subtitle_failed",
                        &[&name],
                        Some(&e.to_string()),
                    );
                }
            }
        }
        inputs
    }

    /// Merges the tracks into the download's file (converting them when the output settings ask for it); returns
    /// its size and the subtitles to save beside it.
    pub(crate) async fn mux(
        self: &Arc<Self>,
        run: &Arc<Run>,
        d: &Download,
        stream: &Stream,
        files: &[PathBuf],
        tracker: &Arc<MergeTracker>,
        direct: bool,
    ) -> Result<(u64, Vec<Input>), DownloadError> {
        let ffmpeg = self.platform.ffmpeg().ok_or_else(|| {
            DownloadError::Unknown("ffmpeg is needed for streams with separate audio and video".into())
        })?;
        let base = self.working_base(d);
        if !stream.subtitles.is_empty() {
            tracker.enter(MergeStage::Subtitles, 0);
        }
        let subtitles = self.fetch_subtitles(d, stream, &base).await;
        if subtitles.is_empty() {
            self.log.say(
                LogLevel::Info,
                LogCategory::Storage,
                Some(d),
                "log_merging",
                &[&stream.audio.len()],
                None,
            );
        } else {
            self.log.say(
                LogLevel::Info,
                LogCategory::Storage,
                Some(d),
                "log_merging_subtitles",
                &[&stream.audio.len(), &subtitles.len()],
                None,
            );
        }
        let audio: Vec<Input> = stream
            .audio
            .iter()
            .zip(&files[1..])
            .map(|(t, f)| Input {
                file: f.clone(),
                name: t.name.clone(),
                language: t.language.clone(),
            })
            .collect();
        let part = d.part_ref.as_deref().and_then(|p| self.storage.local_path(p));
        let output = match (&part, direct) {
            (Some(part), true) => part.clone(),
            _ => self.platform.cache_dir().join("hls").join(format!("{}.mp4", d.id)),
        };
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(|e| storage_error(&e))?;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        tracker.enter(MergeStage::Muxing, (stream.video.media.duration() * 1000.0) as u64);
        let web_ready = tracker.stages.contains(&MergeStage::Finalizing);
        let muxed = if web_ready {
            Self::with_suffix(&output, ".mux.mp4")
        } else {
            output.clone()
        };
        let ticker = self.live_ticker_for(run);
        let cleanup = scopeguard(muxed.clone(), output.clone());
        let mut beside = Vec::new();
        if d.output.needs_processing() {
            let job = output_job(stream, &files[0], &audio, &subtitles, &muxed);
            beside = self.convert_output(d, job, tracker).await?;
        } else {
            let chapters = (d.output.chapters != saganak_domain::output::ChapterMode::Drop).then_some(&stream.chapters);
            let inputs = (&files[0], &audio[..], &subtitles[..]);
            mux_tracks(&ffmpeg, inputs, &muxed, chapters.map_or(&[][..], |c| c), tracker).await?;
        }
        if web_ready {
            let (from, to, t) = (muxed.clone(), output.clone(), Arc::clone(tracker));
            t.enter(MergeStage::Finalizing, std::fs::metadata(&from).map_or(0, |m| m.len()));
            tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                let progress = Arc::clone(&t);
                if saganak_media::rewrite(&from, &to, move |done| progress.set_done(done))? == Faststart::Unchanged {
                    std::fs::copy(&from, &to)?;
                }
                Ok(())
            })
            .await
            .map_err(|e| DownloadError::Unknown(e.to_string()))?
            .map_err(|e| storage_error(&e))?;
        }
        let size = std::fs::metadata(&output).map_err(|e| storage_error(&e))?.len();
        if !direct {
            self.copy_merged(d, &output, tracker).await?;
        }
        let kept: Vec<&Path> = beside.iter().map(|s| s.file.as_path()).collect();
        for f in files.iter().chain(subtitles.iter().map(|s| &s.file)) {
            if !kept.contains(&f.as_path()) {
                let _ = std::fs::remove_file(f);
            }
        }
        self.repo.update(d.id, |d| d.progress_state = None);
        drop(ticker);
        drop(cleanup);
        Ok((size, beside))
    }

    /// Copies a file merged in the cache into the download's own (non-local) file.
    async fn copy_merged(&self, d: &Download, output: &Path, tracker: &Arc<MergeTracker>) -> Result<(), DownloadError> {
        let size = std::fs::metadata(output).map_err(|e| storage_error(&e))?.len();
        tracker.enter(MergeStage::Saving, size);
        let part = d.part_ref.clone().unwrap_or_default();
        let sink = self
            .storage
            .open_sink(&d.storage, &part, None)
            .map_err(|e| storage_error(&e))?;
        let (output, t) = (output.to_path_buf(), Arc::clone(tracker));
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            use std::io::Read;
            sink.truncate(0)?;
            let mut input = std::fs::File::open(&output)?;
            let mut buffer = vec![0; 1 << 20];
            let mut at = 0u64;
            loop {
                let n = input.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                sink.write_at(at, &buffer[..n])?;
                at += n as u64;
                t.set_done(at);
            }
            sink.sync()?;
            std::fs::remove_file(&output)
        })
        .await
        .map_err(|e| DownloadError::Unknown(e.to_string()))?
        .map_err(|e| storage_error(&e))
    }

    /// The stream's segment states; `None` when it isn't a stream or its playlists can't be read.
    pub async fn stream_segments(self: &Arc<Self>, id: DownloadId) -> Option<Vec<StreamTrackView>> {
        if let Some(Active::Stream(s)) = self.running(id).and_then(|r| r.active()) {
            return Some(s.view());
        }
        if let Some(s) = lock(&self.stream_views).get(&id) {
            return Some(s.view());
        }
        let d = self.repo.get(id)?;
        let saved = StreamProgress::decode_all(d.progress_state.as_deref()?)?;
        d.part_ref.as_ref()?;
        let can_mux = self.platform.ffmpeg().is_some();
        let mut stream = if d.page.is_some() {
            self.page_stream(&d).await.ok()?.0
        } else {
            saganak_stream::load_stream(
                &self.client(),
                d.request_url(),
                &d.options,
                can_mux,
                &stream_choice(d.stream.as_ref()),
            )
            .await
            .ok()??
        };
        clip_stream(&mut stream, &d);
        if stream.tracks().count() != saved.len() {
            return None;
        }
        let base = self.working_base(&d);
        let downloaders = stream
            .tracks()
            .enumerate()
            .map(|(i, t)| {
                let options = StreamOptions {
                    resume: Some(saved[i].clone()),
                    ..StreamOptions::new(1, Self::with_suffix(&base, &format!(".s{i}")))
                };
                Arc::new(StreamDownloader::new(
                    self.client(),
                    t.media.clone(),
                    d.options.clone(),
                    Arc::new(MemorySink::default()),
                    options,
                    StreamHooks::default(),
                ))
            })
            .collect();
        let tracks = Arc::new(StreamTracks { stream, downloaders });
        if self.running(id).is_none() {
            lock(&self.stream_views).insert(id, Arc::clone(&tracks));
        }
        Some(tracks.view())
    }
}

/// The tracks of a downloaded stream, each with where it starts, for the output step.
/// Puts the video, its sound tracks, subtitles and chapters into one file with ffmpeg.
async fn mux_tracks(
    ffmpeg: &Path,
    (video, audio, subtitles): (&PathBuf, &[Input], &[Input]),
    output: &Path,
    chapters: &[saganak_domain::output::Chapter],
    tracker: &Arc<MergeTracker>,
) -> Result<(), DownloadError> {
    let progress = Arc::clone(tracker);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    saganak_media::mux(ffmpeg, video, audio, output, subtitles, chapters, move |p| {
        progress.muxed((p.seconds * 1000.0) as u64, p.bytes, p.speed);
    })
    .await
    .map_err(|e| DownloadError::Unknown(e.to_string()))
}

fn output_job(stream: &Stream, video: &Path, audio: &[Input], subtitles: &[Input], output: &Path) -> OutputJob {
    let start = |i: usize| stream.offsets.get(i).copied().unwrap_or(0.0);
    OutputJob {
        main: Source {
            input: Input::new(video),
            starts_at: start(0),
        },
        audio: audio
            .iter()
            .enumerate()
            .map(|(i, a)| Source {
                input: a.clone(),
                starts_at: start(i + 1),
            })
            .collect(),
        subtitles: subtitles.to_vec(),
        output: output.to_path_buf(),
        length: stream.video.media.duration(),
        fallback: if stream.video.media.extension == "webm" {
            Container::Webm
        } else {
            Container::Mp4
        },
    }
}

/// Deletes the intermediate merged file when merging ends, however it ends.
struct Cleanup {
    muxed: PathBuf,
    output: PathBuf,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if self.muxed != self.output {
            let _ = std::fs::remove_file(&self.muxed);
        }
    }
}

const fn scopeguard(muxed: PathBuf, output: PathBuf) -> Cleanup {
    Cleanup { muxed, output }
}
