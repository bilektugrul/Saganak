//! What a download should become once its bytes are in: another container, an audio-only file, a cut, subtitles
//! beside it instead of inside, a cover picture.

use serde::{Deserialize, Serialize};

text_enum! {
    pub enum Container {
        Mp4 = "MP4",
        Mkv = "MKV",
        Webm = "WEBM",
        Mp3 = "MP3",
        M4a = "M4A",
        Opus = "OPUS",
        Flac = "FLAC",
    }
}

impl Container {
    pub const fn is_audio(self) -> bool {
        matches!(self, Self::Mp3 | Self::M4a | Self::Opus | Self::Flac)
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Webm => "webm",
            Self::Mp3 => "mp3",
            Self::M4a => "m4a",
            Self::Opus => "opus",
            Self::Flac => "flac",
        }
    }

    /// Whether the audio has to be encoded again (MP4 and MKV take the source's AAC or Opus as they are).
    pub const fn encodes_audio(self) -> bool {
        matches!(self, Self::Mp3 | Self::Opus | Self::Flac)
    }

    /// Whether a bit rate can be chosen.
    pub const fn lossy_audio(self) -> bool {
        matches!(self, Self::Mp3 | Self::Opus | Self::M4a)
    }

    /// Whether the container can hold a cover picture.
    pub const fn takes_cover(self) -> bool {
        matches!(self, Self::Mp3 | Self::M4a | Self::Flac)
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|c| c.extension().eq_ignore_ascii_case(ext))
    }
}

/// A named part of a video, in milliseconds from its start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapter {
    pub start_ms: u64,
    pub end_ms: u64,
    pub title: String,
}

text_enum! {
    pub enum ChapterMode {
        Keep = "KEEP",
        Split = "SPLIT",
        Drop = "DROP",
    }
}

/// A part of the video, from `start_ms` to `end_ms`. A quick cut keeps the stream as it is and starts at the
/// nearest key frame before `start_ms`; a precise one encodes the video again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clip {
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub precise: bool,
}

impl Clip {
    pub const fn length_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputSpec {
    /// `None` keeps the source's own container.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<Container>,
    /// Kbps for a lossy audio container; `None` picks one close to the source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_bitrate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<Clip>,
    /// Subtitles saved as files beside the video instead of inside it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub separate_subtitles: bool,
    pub chapters: ChapterMode,
    /// A picture to put into an audio file as its cover.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

impl Default for OutputSpec {
    fn default() -> Self {
        Self {
            container: None,
            audio_bitrate: None,
            clip: None,
            separate_subtitles: false,
            chapters: ChapterMode::Keep,
            cover_url: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputError {
    /// The clip ends at or before it starts.
    EmptyClip,
    /// A bit rate for a container that has none (FLAC, video).
    NoBitrate,
    /// A cover for a container that can't hold one.
    NoCover,
}

impl std::fmt::Display for OutputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::EmptyClip => "the part ends before it starts",
            Self::NoBitrate => "this format has no bit rate to choose",
            Self::NoCover => "this format can't hold a cover picture",
        })
    }
}

impl std::error::Error for OutputError {}

impl OutputSpec {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn audio_only(&self) -> bool {
        self.container.is_some_and(Container::is_audio)
    }

    /// Whether anything has to happen to the file after downloading.
    pub fn needs_processing(&self) -> bool {
        !self.is_default()
    }

    /// Whether the work needs an ffmpeg that can encode, not only copy streams.
    pub fn needs_encoder(&self) -> bool {
        self.container.is_some_and(Container::encodes_audio) || self.clip.is_some_and(|c| c.precise)
    }

    pub fn validate(&self) -> Result<(), OutputError> {
        if let Some(clip) = self.clip
            && clip.end_ms <= clip.start_ms
        {
            return Err(OutputError::EmptyClip);
        }
        if self.audio_bitrate.is_some() && !self.container.is_some_and(Container::lossy_audio) {
            return Err(OutputError::NoBitrate);
        }
        if self.cover_url.is_some() && !self.container.is_some_and(Container::takes_cover) {
            return Err(OutputError::NoCover);
        }
        Ok(())
    }

    /// The file name with the extension the container asks for.
    pub fn file_name(&self, name: &str) -> String {
        let Some(container) = self.container else {
            return name.to_owned();
        };
        let stem = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() && ext.len() <= 5 && !ext.contains(' ') => stem,
            _ => name,
        };
        format!("{stem}.{}", container.extension())
    }
}

/// Reads a time typed as `ss`, `mm:ss` or `h:mm:ss` (seconds may have a fraction, `.` or `,`) as milliseconds.
pub fn parse_time(text: &str) -> Option<u64> {
    let text = text.trim().replace(',', ".");
    if text.is_empty() {
        return None;
    }
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut ms = 0f64;
    for (i, part) in parts.iter().enumerate() {
        let value: f64 = part.trim().parse().ok().filter(|v: &f64| v.is_finite() && *v >= 0.0)?;
        if (i + 1 < parts.len() && value.fract() != 0.0) || (i > 0 && value >= 60.0) {
            return None;
        }
        ms = ms * 60.0 + value;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some((ms * 1000.0).round() as u64)
}

/// Writes milliseconds as `m:ss` or `h:mm:ss`.
pub fn format_time(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_what_goes_together() {
        let mut spec = OutputSpec::default();
        assert!(spec.is_default() && spec.validate().is_ok() && !spec.needs_processing());
        spec.clip = Some(Clip {
            start_ms: 5000,
            end_ms: 5000,
            precise: false,
        });
        assert_eq!(spec.validate(), Err(OutputError::EmptyClip));
        spec.clip = Some(Clip {
            start_ms: 5000,
            end_ms: 65_000,
            precise: false,
        });
        assert!(spec.validate().is_ok() && !spec.needs_encoder());
        spec.audio_bitrate = Some(320);
        assert_eq!(spec.validate(), Err(OutputError::NoBitrate));
        spec.container = Some(Container::Mp3);
        assert!(spec.validate().is_ok() && spec.needs_encoder() && spec.audio_only());
        spec.container = Some(Container::Flac);
        assert_eq!(spec.validate(), Err(OutputError::NoBitrate));
        spec.audio_bitrate = None;
        spec.cover_url = Some("https://x.test/c.jpg".into());
        assert!(spec.validate().is_ok());
        spec.container = Some(Container::Mp4);
        assert_eq!(spec.validate(), Err(OutputError::NoCover));
    }

    #[test]
    fn names_the_file_for_its_container() {
        let spec = OutputSpec {
            container: Some(Container::Mp3),
            ..OutputSpec::default()
        };
        assert_eq!(spec.file_name("Episode 7.mp4"), "Episode 7.mp3");
        assert_eq!(spec.file_name("Dr. Who"), "Dr. Who.mp3");
        assert_eq!(OutputSpec::default().file_name("a.mp4"), "a.mp4");
        assert_eq!(Container::from_extension("FLAC"), Some(Container::Flac));
    }

    #[test]
    fn stores_only_what_was_chosen() {
        assert_eq!(
            serde_json::to_string(&OutputSpec::default()).unwrap(),
            r#"{"chapters":"KEEP"}"#
        );
        let spec = OutputSpec {
            container: Some(Container::Opus),
            clip: Some(Clip {
                start_ms: 1,
                end_ms: 2,
                precise: true,
            }),
            ..OutputSpec::default()
        };
        let text = serde_json::to_string(&spec).unwrap();
        assert_eq!(serde_json::from_str::<OutputSpec>(&text).unwrap(), spec);
    }

    #[test]
    fn reads_and_writes_times() {
        assert_eq!(parse_time("90"), Some(90_000));
        assert_eq!(parse_time("1:30"), Some(90_000));
        assert_eq!(parse_time(" 1:02:03,5 "), Some(3_723_500));
        assert_eq!(parse_time("1:75"), None);
        assert_eq!(parse_time("a:10"), None);
        assert_eq!(parse_time(""), None);
        assert_eq!(format_time(90_000), "1:30");
        assert_eq!(format_time(3_723_500), "1:02:03");
    }
}
