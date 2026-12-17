//! Turning downloaded tracks into the file that was asked for: a part of the video, another container, audio only
//! with another codec, a cover picture, subtitles inside or not.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use saganak_domain::output::Container;

use crate::ffmpeg::{Input, MuxError, Progress, run};
use crate::language::iso639_2;

/// A downloaded track and where it starts on the original timeline (a stream cut to a part starts at the first
/// segment it kept).
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub input: Input,
    pub starts_at: f64,
}

impl Source {
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self {
            input: Input::new(file),
            starts_at: 0.0,
        }
    }
}

/// Everything ffmpeg needs for one output file.
#[derive(Clone, Debug, PartialEq)]
pub struct Conversion {
    /// The video, or the only source of an audio file.
    pub main: Source,
    pub audio: Vec<Source>,
    /// Subtitles to put inside the file.
    pub subtitles: Vec<Input>,
    pub output: PathBuf,
    pub container: Container,
    /// Kbps; `None` lets the encoder pick (VBR for MP3).
    pub audio_bitrate: Option<u32>,
    /// Seconds on the original timeline, and whether to cut exactly (encoding the video again).
    pub clip: Option<(f64, f64, bool)>,
    pub cover: Option<PathBuf>,
    pub drop_chapters: bool,
}

/// What the ffmpeg at hand can encode; a remux-only build can do none of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct Encoders {
    pub mp3: bool,
    pub opus: bool,
    pub flac: bool,
    pub aac: bool,
    pub h264: bool,
    pub vp9: bool,
}

impl Encoders {
    /// Reads `ffmpeg -encoders`.
    pub fn parse(listing: &str) -> Self {
        let has = |name: &str| listing.lines().any(|line| line.split_whitespace().nth(1) == Some(name));
        Self {
            mp3: has("libmp3lame"),
            opus: has("libopus"),
            flac: has("flac"),
            aac: has("aac"),
            h264: has("libx264"),
            vp9: has("libvpx-vp9"),
        }
    }

    pub async fn of(ffmpeg: &Path) -> Self {
        let mut command = tokio::process::Command::new(ffmpeg);
        command.args(["-hide_banner", "-encoders"]).kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        match command.output().await {
            Ok(out) => Self::parse(&String::from_utf8_lossy(&out.stdout)),
            Err(_) => Self::default(),
        }
    }

    /// Whether `container` can be made, and a precise cut when `precise`.
    pub const fn can_make(&self, container: Container, precise: bool) -> bool {
        let audio = match container {
            Container::Mp3 => self.mp3,
            Container::Opus => self.opus,
            Container::Flac => self.flac,
            Container::M4a | Container::Mp4 | Container::Mkv | Container::Webm => true,
        };
        let video = !precise
            || match container {
                Container::Webm => self.vp9 && self.opus,
                Container::Mp4 | Container::Mkv => self.h264 && self.aac,
                _ => true,
            };
        audio && video
    }
}

#[derive(Default)]
struct Args(Vec<OsString>);

impl Args {
    fn add(&mut self, items: &[&str]) {
        self.0.extend(items.iter().map(OsString::from));
    }

    fn file(&mut self, path: &Path) {
        self.0.push(path.into());
    }
}

fn seconds(value: f64) -> String {
    format!("{:.3}", value.max(0.0))
}

impl Conversion {
    pub fn arguments(&self) -> Vec<OsString> {
        let mut a = Args::default();
        a.add(&["-hide_banner", "-loglevel", "error", "-y"]);
        let (inputs, cover) = self.inputs(&mut a);
        self.maps(&mut a, inputs, cover);
        self.codecs(&mut a);
        self.metadata(&mut a);
        if self.drop_chapters {
            a.add(&["-map_chapters", "-1"]);
        }
        if self.clip.is_some_and(|(_, _, precise)| !precise) {
            a.add(&["-avoid_negative_ts", "make_zero"]);
        }
        let format = match self.container {
            Container::Mp4 => "mp4",
            Container::Mkv => "matroska",
            Container::Webm => "webm",
            Container::Mp3 => "mp3",
            Container::M4a => "ipod",
            Container::Opus => "opus",
            Container::Flac => "flac",
        };
        a.add(&["-progress", "pipe:1", "-nostats", "-f", format]);
        a.file(&self.output);
        a.0
    }

    fn audio_only(&self) -> bool {
        self.container.is_audio()
    }

    /// The audio tracks that go in: only the first one for an audio file.
    fn audio_sources(&self) -> &[Source] {
        if self.audio_only() {
            &self.audio[..self.audio.len().min(1)]
        } else {
            &self.audio
        }
    }

    fn embedded_subtitles(&self) -> &[Input] {
        if self.audio_only() { &[] } else { &self.subtitles }
    }

    /// Adds the inputs; returns how many tracks came before the subtitles, and whether a cover was added.
    fn inputs(&self, a: &mut Args) -> (usize, bool) {
        let sources: Vec<&Source> = std::iter::once(&self.main).chain(self.audio_sources()).collect();
        for source in &sources {
            if let Some((start, _, _)) = self.clip {
                a.add(&["-ss", &seconds(start - source.starts_at)]);
            }
            a.add(&["-i"]);
            a.file(&source.input.file);
        }
        for subtitle in self.embedded_subtitles() {
            a.add(&["-i"]);
            a.file(&subtitle.file);
        }
        let cover = self
            .cover
            .as_ref()
            .filter(|_| self.audio_only() && self.container.takes_cover());
        if let Some(cover) = cover {
            a.add(&["-i"]);
            a.file(cover);
        }
        if let Some((start, end, _)) = self.clip {
            a.add(&["-t", &seconds(end - start)]);
        }
        (sources.len(), cover.is_some())
    }

    fn maps(&self, a: &mut Args, inputs: usize, cover: bool) {
        if self.audio_only() {
            let index = usize::from(!self.audio.is_empty());
            a.add(&["-map", &format!("{index}:a:0")]);
            if cover {
                let cover = inputs + self.embedded_subtitles().len();
                a.add(&[
                    "-map",
                    &format!("{cover}:v:0"),
                    "-c:v",
                    "mjpeg",
                    "-disposition:v:0",
                    "attached_pic",
                ]);
            }
            return;
        }
        a.add(&["-map", "0:v"]);
        if self.audio.is_empty() {
            a.add(&["-map", "0:a?"]);
        }
        for i in 0..self.audio.len() {
            a.add(&["-map", &format!("{}:a", i + 1)]);
        }
        for i in 0..self.embedded_subtitles().len() {
            a.add(&["-map", &format!("{}:s", inputs + i)]);
        }
    }

    fn codecs(&self, a: &mut Args) {
        let precise = self.clip.is_some_and(|(_, _, p)| p);
        let bitrate = self.audio_bitrate.map(|b| format!("{b}k"));
        match self.container {
            Container::Mp3 => {
                a.add(&["-c:a", "libmp3lame"]);
                match &bitrate {
                    Some(b) => a.add(&["-b:a", b]),
                    None => a.add(&["-q:a", "0"]),
                }
            }
            Container::Opus => a.add(&["-c:a", "libopus", "-b:a", bitrate.as_deref().unwrap_or("160k")]),
            Container::Flac => a.add(&["-c:a", "flac"]),
            Container::M4a => match &bitrate {
                Some(b) => a.add(&["-c:a", "aac", "-b:a", b]),
                None => a.add(&["-c:a", "copy"]),
            },
            Container::Webm if precise => a.add(&["-c:v", "libvpx-vp9", "-crf", "32", "-b:v", "0", "-c:a", "libopus"]),
            Container::Mp4 | Container::Mkv if precise => {
                a.add(&[
                    "-c:v", "libx264", "-crf", "18", "-preset", "veryfast", "-c:a", "aac", "-b:a", "192k",
                ]);
            }
            Container::Mp4 | Container::Mkv | Container::Webm => a.add(&["-c:v", "copy", "-c:a", "copy"]),
        }
        if !self.embedded_subtitles().is_empty() {
            let codec = match self.container {
                Container::Mkv => "srt",
                Container::Webm => "webvtt",
                _ => "mov_text",
            };
            a.add(&["-c:s", codec]);
        }
    }

    fn metadata(&self, a: &mut Args) {
        let audio: Vec<&Input> = if self.audio_only() {
            Vec::new()
        } else {
            self.audio.iter().map(|s| &s.input).collect()
        };
        for (kind, inputs) in [("a", audio), ("s", self.embedded_subtitles().iter().collect())] {
            for (i, input) in inputs.iter().enumerate() {
                let stream = format!("-metadata:s:{kind}:{i}");
                if let Some(code) = input.language.as_deref().and_then(iso639_2) {
                    a.add(&[&stream, &format!("language={code}")]);
                }
                if let Some(name) = input.name.as_deref().filter(|n| !n.trim().is_empty()) {
                    a.add(&[&stream, &format!("title={name}")]);
                }
                if kind == "a" {
                    a.add(&[&format!("-disposition:a:{i}"), if i == 0 { "default" } else { "0" }]);
                }
            }
        }
    }

    /// The length of the result in seconds, when known, for turning ffmpeg's reports into a share.
    pub fn length(&self, source_length: f64) -> f64 {
        self.clip.map_or(source_length, |(start, end, _)| end - start)
    }
}

/// Runs the conversion; `on_progress` gets ffmpeg's reports about twice a second. Dropping the future kills ffmpeg.
pub async fn convert(
    ffmpeg: &Path,
    conversion: &Conversion,
    on_progress: impl FnMut(Progress) + Send,
) -> Result<(), MuxError> {
    run(ffmpeg, conversion.arguments(), on_progress).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(c: &Conversion) -> String {
        c.arguments()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn base(container: Container) -> Conversion {
        Conversion {
            main: Source::new("v.mp4"),
            audio: Vec::new(),
            subtitles: Vec::new(),
            output: "out".into(),
            container,
            audio_bitrate: None,
            clip: None,
            cover: None,
            drop_chapters: false,
        }
    }

    #[test]
    fn cuts_quickly_from_where_each_track_starts() {
        let mut c = base(Container::Mp4);
        c.main.starts_at = 20.0;
        c.audio = vec![Source {
            input: Input::new("a.mp4"),
            starts_at: 18.0,
        }];
        c.clip = Some((25.0, 65.0, false));
        let args = text(&c);
        assert!(
            args.contains("-ss 5.000 -i v.mp4 -ss 7.000 -i a.mp4 -t 40.000"),
            "{args}"
        );
        assert!(args.contains("-map 0:v -map 1:a -c:v copy -c:a copy"), "{args}");
        assert!(args.contains("-avoid_negative_ts make_zero"), "{args}");
        assert!(args.ends_with("-f mp4 out"), "{args}");
    }

    #[test]
    fn encodes_again_for_a_precise_cut() {
        let mut c = base(Container::Mkv);
        c.clip = Some((1.0, 2.5, true));
        c.subtitles = vec![Input {
            file: "s.vtt".into(),
            name: None,
            language: Some("tr".into()),
        }];
        let args = text(&c);
        assert!(args.contains("-c:v libx264 -crf 18"), "{args}");
        assert!(args.contains("-map 1:s"), "{args}");
        assert!(args.contains("-c:s srt -metadata:s:s:0 language=tur"), "{args}");
        assert!(!args.contains("avoid_negative_ts"), "{args}");
        assert!(args.ends_with("-f matroska out"), "{args}");
    }

    #[test]
    fn makes_audio_files_with_a_cover() {
        let mut c = base(Container::Mp3);
        c.audio = vec![Source::new("a.m4a"), Source::new("b.m4a")];
        c.audio_bitrate = Some(320);
        c.cover = Some("cover.jpg".into());
        c.subtitles = vec![Input::new("s.vtt")];
        let args = text(&c);
        assert!(args.contains("-i v.mp4 -i a.m4a -i cover.jpg"), "{args}");
        assert!(!args.contains("b.m4a") && !args.contains("s.vtt"), "{args}");
        assert!(
            args.contains("-map 1:a:0 -map 2:v:0 -c:v mjpeg -disposition:v:0 attached_pic"),
            "{args}"
        );
        assert!(args.contains("-c:a libmp3lame -b:a 320k"), "{args}");
        assert!(args.ends_with("-f mp3 out"), "{args}");

        let mut vbr = base(Container::Mp3);
        vbr.cover = Some("c.jpg".into());
        let args = text(&vbr);
        assert!(
            args.contains("-map 0:a:0 -map 1:v:0") && args.contains("-q:a 0"),
            "{args}"
        );
        let opus = text(&base(Container::Opus));
        assert!(
            opus.contains("-c:a libopus -b:a 160k") && !opus.contains("cover"),
            "{opus}"
        );
        assert!(text(&base(Container::M4a)).contains("-c:a copy -progress pipe:1 -nostats -f ipod"));
    }

    #[test]
    fn reads_what_ffmpeg_can_encode() {
        let listing = " V....D libx264  H.264\n A....D aac   AAC\n A....D libmp3lame MP3\n";
        let e = Encoders::parse(listing);
        assert!(e.h264 && e.aac && e.mp3 && !e.opus && !e.flac);
        assert!(e.can_make(Container::Mp3, false) && !e.can_make(Container::Opus, false));
        assert!(e.can_make(Container::Mp4, true) && !e.can_make(Container::Webm, true));
        assert!(Encoders::default().can_make(Container::Mp4, false));
        assert!(!Encoders::default().can_make(Container::Mp4, true));
    }
}
