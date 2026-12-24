//! Turning a finished download into what its output settings ask for: another container, audio only, a part of
//! the video, a cover picture, subtitles beside the file.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use saganak_domain::download::{Download, DownloadId};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::output::Container;
use saganak_media::{Conversion, Encoders, Input, Source};
use saganak_net::DownloadError;

use crate::events::MergeStage;
use crate::job::storage_error;
use crate::run::MergeTracker;
use crate::service::{DownloadService, Inner};

/// The tracks to turn into the download's file.
pub struct OutputJob {
    pub main: Source,
    pub audio: Vec<Source>,
    pub subtitles: Vec<Input>,
    pub output: PathBuf,
    /// The source's length in seconds, for progress.
    pub length: f64,
    /// The container when the settings keep the source's.
    pub fallback: Container,
}

#[allow(clippy::cast_precision_loss)]
fn seconds(ms: u64) -> f64 {
    ms as f64 / 1000.0
}

impl Inner {
    /// Runs ffmpeg for `job`; returns the subtitle files to save beside the file, when the settings ask for that.
    pub(crate) async fn convert_output(
        &self,
        d: &Download,
        job: OutputJob,
        tracker: &Arc<MergeTracker>,
    ) -> Result<Vec<Input>, DownloadError> {
        let ffmpeg = self
            .platform
            .ffmpeg()
            .ok_or_else(|| DownloadError::Unknown("ffmpeg is needed to convert or cut the file".into()))?;
        let spec = &d.output;
        let container = spec.container.unwrap_or(job.fallback);
        let precise = spec.clip.is_some_and(|c| c.precise);
        if spec.needs_encoder() && !Encoders::of(&ffmpeg).await.can_make(container, precise) {
            return Err(DownloadError::Unknown(format!(
                "this ffmpeg can't make {container} files{}",
                if precise { " or cut exactly" } else { "" }
            )));
        }
        let cover = match &spec.cover_url {
            Some(url) if container.takes_cover() => self.fetch_cover(d, url, &job.output).await,
            _ => None,
        };
        let (subtitles, beside) = if spec.separate_subtitles || container.is_audio() {
            (
                Vec::new(),
                if container.is_audio() {
                    Vec::new()
                } else {
                    job.subtitles
                },
            )
        } else {
            (job.subtitles, Vec::new())
        };
        let mut conversion = Conversion {
            main: job.main,
            audio: job.audio,
            subtitles,
            output: job.output,
            container,
            audio_bitrate: spec.audio_bitrate,
            clip: spec.clip.map(|c| (seconds(c.start_ms), seconds(c.end_ms), c.precise)),
            cover: cover.clone(),
            drop_chapters: spec.chapters == saganak_domain::output::ChapterMode::Drop,
        };
        self.log.say(
            LogLevel::Info,
            LogCategory::Storage,
            Some(d),
            "log_converting",
            &[&container],
            spec.clip
                .map(|c| {
                    format!(
                        "{} - {}",
                        self.log.duration(c.start_ms / 1000),
                        self.log.duration(c.end_ms / 1000)
                    )
                })
                .as_deref(),
        );
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        tracker.enter(MergeStage::Muxing, (conversion.length(job.length) * 1000.0) as u64);
        let run = |conversion: Conversion| {
            let (ffmpeg, progress) = (ffmpeg.clone(), Arc::clone(tracker));
            async move {
                saganak_media::convert(&ffmpeg, &conversion, move |p| {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    progress.muxed((p.seconds * 1000.0) as u64, p.bytes, p.speed);
                })
                .await
            }
        };
        let mut result = run(conversion.clone()).await;
        // An M4A takes AAC as it is, but not Opus.
        if result.is_err()
            && container == Container::M4a
            && conversion.audio_bitrate.is_none()
            && Encoders::of(&ffmpeg).await.aac
        {
            conversion.audio_bitrate = Some(192);
            result = run(conversion).await;
        }
        if let Some(cover) = cover {
            let _ = std::fs::remove_file(cover);
        }
        result.map_err(|e| DownloadError::Unknown(e.to_string()))?;
        Ok(beside)
    }

    async fn fetch_cover(&self, d: &Download, url: &str, next_to: &Path) -> Option<PathBuf> {
        let client = self.client();
        let request = client.get(url, &d.options, None);
        let fetched = match client.send(request).await {
            Ok(response) if response.status().is_success() => response.bytes().await,
            Ok(response) => Err(DownloadError::Http {
                code: response.status().as_u16(),
                message: response.status().to_string(),
            }),
            Err(e) => Err(e),
        };
        let file = next_to.with_extension("cover.jpg");
        match fetched.and_then(|bytes| std::fs::write(&file, bytes).map_err(|e| storage_error(&e))) {
            Ok(()) => Some(file),
            Err(e) => {
                self.log.say(
                    LogLevel::Warn,
                    LogCategory::Storage,
                    Some(d),
                    "log_cover_failed",
                    &[],
                    Some(&e.to_string()),
                );
                None
            }
        }
    }

    /// Saves subtitle files next to the finished file as `name.language.ext`, then removes the working copies.
    pub(crate) fn place_subtitles(&self, id: DownloadId, files: &[Input]) {
        let target = self
            .repo
            .get(id)
            .and_then(|d| d.file_ref.as_deref().and_then(|f| self.storage.local_path(f)));
        for (i, sub) in files.iter().enumerate() {
            if let Some(file) = &target {
                let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let tag = sub.language.clone().unwrap_or_else(|| (i + 1).to_string());
                let ext = sub.file.extension().unwrap_or_default().to_string_lossy().into_owned();
                let _ = std::fs::copy(&sub.file, file.with_file_name(format!("{stem}.{tag}.{ext}")));
            }
            let _ = std::fs::remove_file(&sub.file);
        }
    }

    /// Converts a finished plain file in place; returns its new size. A file that isn't on a local disk is left
    /// as it is.
    pub(crate) async fn process_file(
        &self,
        d: &Download,
        size: u64,
        tracker: &Arc<MergeTracker>,
    ) -> Result<u64, DownloadError> {
        let Some(part) = d.part_ref.as_deref().and_then(|p| self.storage.local_path(p)) else {
            self.log.say(
                LogLevel::Warn,
                LogCategory::Storage,
                Some(d),
                "log_convert_skipped",
                &[],
                None,
            );
            return Ok(size);
        };
        let ext = Path::new(&d.file_name)
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let output = self.platform.cache_dir().join("output").join(format!("{}.{ext}", d.id));
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(|e| storage_error(&e))?;
        }
        let source_ext = part
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.trim_end_matches(".part").rsplit_once('.').map(|(_, e)| e.to_owned()))
            .unwrap_or_default();
        let job = OutputJob {
            main: Source::new(&part),
            audio: Vec::new(),
            subtitles: Vec::new(),
            output: output.clone(),
            length: 0.0,
            fallback: Container::from_extension(&source_ext).unwrap_or(Container::Mp4),
        };
        let done = self.convert_output(d, job, tracker).await;
        if let Err(e) = done {
            let _ = std::fs::remove_file(&output);
            return Err(e);
        }
        std::fs::copy(&output, &part).map_err(|e| storage_error(&e))?;
        let _ = std::fs::remove_file(&output);
        Ok(std::fs::metadata(&part).map_err(|e| storage_error(&e))?.len())
    }
}

impl DownloadService {
    /// The containers this device's ffmpeg can turn a download into; none without ffmpeg.
    pub async fn output_containers(&self) -> Vec<Container> {
        let Some(ffmpeg) = self.inner.platform.ffmpeg() else {
            return Vec::new();
        };
        let encoders = Encoders::of(&ffmpeg).await;
        let all = Container::ALL.iter().copied();
        all.filter(|c| encoders.can_make(*c, false)).collect()
    }
}
