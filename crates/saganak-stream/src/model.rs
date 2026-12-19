use std::collections::BTreeMap;
use std::fmt::Write as _;

/// An inclusive byte range.
pub type ByteRange = (u64, u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub method: String,
    pub uri: Option<String>,
    pub iv: Option<[u8; 16]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Init {
    pub url: String,
    pub range: Option<ByteRange>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub url: String,
    pub duration: f64,
    pub sequence: u64,
    pub key: Option<Key>,
    pub range: Option<ByteRange>,
}

/// One track's segments. `extension` is what they make when joined: fMP4 segments (with an init segment) make MP4,
/// MPEG-TS segments TS. `mirrors` are address prefixes of servers carrying the same segments.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub segments: Vec<Segment>,
    pub end_list: bool,
    pub init: Option<Init>,
    pub extension: String,
    pub mirrors: Vec<String>,
}

impl Media {
    pub fn duration(&self) -> f64 {
        self.segments.iter().map(|s| s.duration).sum()
    }

    pub fn is_ts(&self) -> bool {
        self.extension == "ts"
    }

    /// Keeps only the segments that overlap `start..end` (seconds) and returns where the first kept one starts, so
    /// the cut inside it can be made after joining. A single-file track is kept whole.
    pub fn clip(&mut self, start: f64, end: f64) -> f64 {
        if self.segments.len() <= 1 {
            return 0.0;
        }
        let mut at = 0.0;
        let mut first = None;
        self.segments.retain(|segment| {
            let (from, to) = (at, at + segment.duration);
            at = to;
            let keep = to > start && from < end;
            if keep && first.is_none() {
                first = Some(from);
            }
            keep
        });
        first.unwrap_or(0.0)
    }
}

/// `bandwidth` (bit/s) and `resolution` ("1920x1080") when the playlist states them.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub url: String,
    pub media: Media,
    pub name: Option<String>,
    pub language: Option<String>,
    pub bandwidth: u64,
    pub resolution: Option<String>,
}

impl Track {
    pub fn new(url: impl Into<String>, media: Media) -> Self {
        Self {
            url: url.into(),
            media,
            name: None,
            language: None,
            bandwidth: 0,
            resolution: None,
        }
    }
}

/// A subtitle to embed: a `WebVTT` or SRT file, or an HLS playlist of `WebVTT` segments.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Subtitle {
    pub url: String,
    pub label: Option<String>,
    pub language: Option<String>,
    pub is_default: bool,
}

/// What to take from a stream. `video`: a quality playlist's address, else the quality with `video_bandwidth`,
/// else the best. `audio`: audio track names; all of them when `None` or none match.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct StreamChoice {
    pub video: Option<String>,
    pub video_bandwidth: u64,
    pub audio: Option<Vec<String>>,
    pub subtitles: Vec<Subtitle>,
}

/// A quality of an HLS stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoOption {
    pub url: String,
    pub bandwidth: u64,
    pub resolution: Option<String>,
}

/// The tracks to download: video (which may hold audio), separate audio tracks, and subtitles to embed.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub video: Track,
    pub audio: Vec<Track>,
    pub dash: bool,
    pub subtitles: Vec<Subtitle>,
    /// Every audio track that can be chosen.
    pub audio_options: Vec<String>,
    /// Subtitles the stream itself offers.
    pub subtitle_options: Vec<Subtitle>,
    /// The qualities an HLS master playlist offers, best first; empty for other streams.
    pub video_options: Vec<VideoOption>,
    /// Audio tracks and subtitles can be merged in (ffmpeg is there).
    pub can_mux: bool,
    /// Where each track (video first, then audio) starts on the original timeline once cut to a part; empty when
    /// it wasn't.
    pub offsets: Vec<f64>,
    /// The video's named parts, written into the file.
    pub chapters: Vec<saganak_domain::output::Chapter>,
}

impl Stream {
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        std::iter::once(&self.video).chain(&self.audio)
    }

    /// A live HLS broadcast: its playlist is still growing.
    pub fn is_live(&self) -> bool {
        !self.dash && !self.video.media.end_list
    }

    pub fn needs_mux(&self) -> bool {
        !self.audio.is_empty() || !self.subtitles.is_empty()
    }

    /// Cuts every track down to the segments around `start..end` (seconds) and notes where each now starts.
    pub fn clip(&mut self, start: f64, end: f64) {
        let mut offsets = vec![self.video.media.clip(start, end)];
        offsets.extend(self.audio.iter_mut().map(|t| t.media.clip(start, end)));
        self.offsets = offsets;
    }

    pub fn extension(&self) -> &str {
        if self.needs_mux() {
            "mp4"
        } else {
            &self.video.media.extension
        }
    }
}

/// Those whose name is in `names`; all of them when `names` is `None` or nothing matches.
pub(crate) fn chosen<T: Clone>(items: &[T], names: Option<&[String]>, name: impl Fn(&T) -> Option<&str>) -> Vec<T> {
    let Some(names) = names else { return items.to_vec() };
    let wanted: Vec<T> = items
        .iter()
        .filter(|i| name(i).is_some_and(|n| names.iter().any(|w| w == n)))
        .cloned()
        .collect();
    if wanted.is_empty() { items.to_vec() } else { wanted }
}

/// Saved progress of one track: segments from the start already in the main file (or skipped) and their bytes,
/// which were skipped, and which failed (segment → error code). Downloaded segments not yet joined wait in their
/// own files.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct StreamProgress {
    pub segments: usize,
    pub bytes: u64,
    pub skipped: Vec<usize>,
    pub failed: BTreeMap<usize, String>,
}

impl StreamProgress {
    /// `hls:segments:bytes`, plus `:s1,2:f3~404,4~410` when some were skipped or failed.
    pub fn encode(&self) -> String {
        let mut out = format!("hls:{}:{}", self.segments, self.bytes);
        if !self.skipped.is_empty() || !self.failed.is_empty() {
            let skipped: Vec<String> = self.skipped.iter().map(ToString::to_string).collect();
            let failed: Vec<String> = self.failed.iter().map(|(i, code)| format!("{i}~{code}")).collect();
            let _ = write!(out, ":s{}:f{}", skipped.join(","), failed.join(","));
        }
        out
    }

    pub fn decode(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split(':').collect();
        if !(parts.len() == 3 || parts.len() == 5) || parts[0] != "hls" {
            return None;
        }
        let mut progress = Self {
            segments: parts[1].parse().ok()?,
            bytes: parts[2].parse().ok()?,
            ..Self::default()
        };
        if parts.len() == 5 {
            progress.skipped = parts[3]
                .trim_start_matches('s')
                .split(',')
                .filter_map(|i| i.parse().ok())
                .collect();
            progress.failed = parts[4]
                .trim_start_matches('f')
                .split(',')
                .filter_map(|e| {
                    let (i, code) = e.split_once('~')?;
                    Some((i.parse().ok()?, code.to_owned()))
                })
                .collect();
        }
        Some(progress)
    }

    /// One record per track, separated by `;`.
    pub fn encode_all(list: &[Self]) -> String {
        list.iter().map(Self::encode).collect::<Vec<_>>().join(";")
    }

    pub fn decode_all(text: &str) -> Option<Vec<Self>> {
        let list: Option<Vec<Self>> = text.split(';').map(Self::decode).collect();
        list.filter(|l| !l.is_empty())
    }
}

#[cfg(test)]
mod tests {
    fn media(durations: &[f64]) -> Media {
        Media {
            segments: durations
                .iter()
                .enumerate()
                .map(|(i, d)| Segment {
                    url: format!("s{i}.ts"),
                    duration: *d,
                    sequence: i as u64,
                    key: None,
                    range: None,
                })
                .collect(),
            end_list: true,
            init: None,
            extension: "ts".into(),
            mirrors: Vec::new(),
        }
    }

    #[test]
    fn clips_to_the_segments_around_a_part() {
        let mut m = media(&[10.0; 12]);
        let offset = m.clip(25.0, 65.0);
        assert_eq!(offset, 20.0);
        assert_eq!(
            m.segments.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(),
            ["s2.ts", "s3.ts", "s4.ts", "s5.ts", "s6.ts"]
        );
        assert!((m.duration() - 50.0).abs() < f64::EPSILON);

        let mut edge = media(&[10.0; 3]);
        assert_eq!(edge.clip(10.0, 20.0), 10.0);
        assert_eq!(edge.segments.len(), 1);

        let mut whole = media(&[600.0]);
        assert_eq!(whole.clip(100.0, 200.0), 0.0);
        assert_eq!(whole.segments.len(), 1);
    }

    use super::*;

    #[test]
    fn progress_round_trips() {
        let plain = StreamProgress {
            segments: 3,
            bytes: 900,
            ..StreamProgress::default()
        };
        assert_eq!(plain.encode(), "hls:3:900");
        let failed = StreamProgress {
            segments: 6,
            bytes: 1200,
            skipped: vec![1, 4],
            failed: BTreeMap::from([(5, "404".to_owned())]),
        };
        assert_eq!(failed.encode(), "hls:6:1200:s1,4:f5~404");
        assert_eq!(StreamProgress::decode(&failed.encode()), Some(failed.clone()));
        let all = StreamProgress::encode_all(&[plain.clone(), failed.clone()]);
        assert_eq!(StreamProgress::decode_all(&all), Some(vec![plain, failed]));
        assert_eq!(StreamProgress::decode("0:0:0"), None);
    }
}
