use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;

use saganak_domain::output::Chapter;

use crate::language::iso639_2;

/// A track to merge in, with the name and language players show for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub file: PathBuf,
    pub name: Option<String>,
    pub language: Option<String>,
}

impl Input {
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self {
            file: file.into(),
            name: None,
            language: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MuxError {
    #[error("ffmpeg could not be started: {0}")]
    Start(std::io::Error),
    #[error("ffmpeg could not merge ({code}): {tail}")]
    Failed { code: i32, tail: String },
}

/// ffmpeg's report: media time written, output size, and speed relative to real time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub seconds: f64,
    pub bytes: u64,
    pub speed: f64,
}

/// Reads `-progress` output line by line; a report is complete at each `progress=` line.
#[derive(Default)]
pub struct ProgressParser {
    current: Progress,
}

impl ProgressParser {
    pub fn feed(&mut self, line: &str) -> Option<Progress> {
        let (key, value) = line.split_once('=')?;
        let value = value.trim();
        match key.trim() {
            "out_time_us" | "out_time_ms" => {
                if let Ok(us) = value.parse::<u64>() {
                    #[allow(clippy::cast_precision_loss)]
                    let seconds = us as f64 / 1_000_000.0;
                    self.current.seconds = seconds;
                }
            }
            "total_size" => {
                if let Ok(bytes) = value.parse() {
                    self.current.bytes = bytes;
                }
            }
            "speed" => {
                if let Ok(speed) = value.trim_end_matches('x').trim().parse() {
                    self.current.speed = speed;
                }
            }
            "progress" => return Some(self.current),
            _ => {}
        }
        None
    }
}

/// `explicit` first, then ffmpeg on `PATH`.
pub fn find(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit.filter(|p| p.is_file()) {
        return Some(path.to_path_buf());
    }
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// The arguments (after the program) that merge `video` with `audio` and `subtitles` into an MP4 without
/// re-encoding; subtitles become MP4 text. The first audio track is the default one.
pub fn arguments(video: &Path, audio: &[Input], output: &Path, subtitles: &[Input]) -> Vec<OsString> {
    arguments_with_chapters(video, audio, output, subtitles, None)
}

/// ffmpeg's metadata file naming `chapters`.
pub fn chapters_file(chapters: &[Chapter]) -> String {
    let escape = |t: &str| {
        t.chars().fold(String::new(), |mut out, c| {
            if matches!(c, '=' | ';' | '#' | '\\' | '\n') {
                out.push('\\');
            }
            out.push(c);
            out
        })
    };
    chapters.iter().fold(String::from(";FFMETADATA1\n"), |mut out, c| {
        let _ = std::fmt::Write::write_fmt(
            &mut out,
            format_args!(
                "[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={}\ntitle={}\n",
                c.start_ms,
                c.end_ms.max(c.start_ms + 1),
                escape(&c.title)
            ),
        );
        out
    })
}

/// Like [`arguments`], taking chapters from the ffmpeg metadata file `chapters`.
pub fn arguments_with_chapters(
    video: &Path,
    audio: &[Input],
    output: &Path,
    subtitles: &[Input],
    chapters: Option<&Path>,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-y", "-i"]
        .map(OsString::from)
        .into();
    args.push(video.into());
    for input in audio.iter().chain(subtitles) {
        args.push("-i".into());
        args.push(input.file.clone().into());
    }
    if let Some(file) = chapters {
        args.push("-i".into());
        args.push(file.into());
    }
    let mut push = |items: &[&str]| args.extend(items.iter().map(OsString::from));
    if chapters.is_some() {
        push(&["-map_chapters", &(1 + audio.len() + subtitles.len()).to_string()]);
    }
    push(&["-map", "0:v"]);
    if audio.is_empty() {
        push(&["-map", "0:a?"]);
    }
    for i in 0..audio.len() {
        push(&["-map", &format!("{}:a", i + 1)]);
    }
    for i in 0..subtitles.len() {
        push(&["-map", &format!("{}:s", audio.len() + i + 1)]);
    }
    push(&["-c", "copy"]);
    if !subtitles.is_empty() {
        push(&["-c:s", "mov_text"]);
    }
    for (kind, inputs) in [("a", audio), ("s", subtitles)] {
        for (i, input) in inputs.iter().enumerate() {
            let stream = format!("-metadata:s:{kind}:{i}");
            if let Some(code) = input.language.as_deref().and_then(iso639_2) {
                push(&[&stream, &format!("language={code}")]);
            }
            if let Some(name) = input.name.as_deref().filter(|n| !n.trim().is_empty()) {
                push(&[
                    &stream,
                    &format!("title={name}"),
                    &stream,
                    &format!("handler_name={name}"),
                ]);
            }
            let default = kind == "a" && i == 0;
            push(&[
                &format!("-disposition:{kind}:{i}"),
                if default { "default" } else { "0" },
            ]);
        }
    }
    push(&["-progress", "pipe:1", "-nostats", "-f", "mp4"]);
    args.push(output.into());
    args
}

/// Runs the merge; `on_progress` gets ffmpeg's reports about twice a second. Dropping the future kills ffmpeg.
pub async fn mux(
    ffmpeg: &Path,
    video: &Path,
    audio: &[Input],
    output: &Path,
    subtitles: &[Input],
    chapters: &[Chapter],
    on_progress: impl FnMut(Progress) + Send,
) -> Result<(), MuxError> {
    if chapters.is_empty() {
        return run(ffmpeg, arguments(video, audio, output, subtitles), on_progress).await;
    }
    let file = output.with_extension("chapters.txt");
    std::fs::write(&file, chapters_file(chapters)).map_err(MuxError::Start)?;
    let result = run(
        ffmpeg,
        arguments_with_chapters(video, audio, output, subtitles, Some(&file)),
        on_progress,
    )
    .await;
    let _ = std::fs::remove_file(&file);
    result
}

/// Runs ffmpeg with `args` (which ask for `-progress pipe:1`), passing its reports on.
pub(crate) async fn run(
    ffmpeg: &Path,
    args: Vec<OsString>,
    mut on_progress: impl FnMut(Progress) + Send,
) -> Result<(), MuxError> {
    let mut command = Command::new(ffmpeg);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command.spawn().map_err(MuxError::Start)?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let errors = tokio::spawn(async move { tail(stderr).await });
    if let Some(stdout) = stdout {
        let mut lines = BufReader::new(stdout).lines();
        let mut parser = ProgressParser::default();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(progress) = parser.feed(&line) {
                on_progress(progress);
            }
        }
    }
    let status = child.wait().await.map_err(MuxError::Start)?;
    let tail = errors.await.unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(MuxError::Failed {
            code: status.code().unwrap_or(-1),
            tail,
        })
    }
}

/// The last lines ffmpeg wrote to its error output.
async fn tail(stream: Option<impl AsyncRead + Unpin>) -> String {
    let Some(stream) = stream else { return String::new() };
    let mut lines = BufReader::new(stream).lines();
    let mut last = VecDeque::with_capacity(5);
    while let Ok(Some(line)) = lines.next_line().await {
        if last.len() == 5 {
            last.pop_front();
        }
        last.push_back(line);
    }
    Vec::from(last).join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(args: &[OsString]) -> String {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn writes_chapters_into_a_metadata_file() {
        let file = chapters_file(&[
            Chapter {
                start_ms: 0,
                end_ms: 61_000,
                title: "Giriş; a=b #1".into(),
            },
            Chapter {
                start_ms: 61_000,
                end_ms: 61_000,
                title: "End".into(),
            },
        ]);
        assert!(file.starts_with(";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=61000\n"));
        assert!(file.contains("title=Giriş\\; a\\=b \\#1\n"));
        assert!(file.contains("START=61000\nEND=61001\n"));
        let args = text(&arguments_with_chapters(
            Path::new("v.mp4"),
            &[],
            Path::new("o.mp4"),
            &[],
            Some(Path::new("c.txt")),
        ));
        assert!(args.contains("-i c.txt -map_chapters 1 -map 0:v"), "{args}");
    }

    #[test]
    fn maps_tracks_names_and_languages() {
        let audio = [
            Input {
                file: "a0.mp4".into(),
                name: Some("Original Audio".into()),
                language: None,
            },
            Input {
                file: "a1.mp4".into(),
                name: Some("Türkçe".into()),
                language: Some("tr".into()),
            },
        ];
        let subs = [Input {
            file: "s0.vtt".into(),
            name: Some("English".into()),
            language: Some("en".into()),
        }];
        let args = text(&arguments(Path::new("v.mp4"), &audio, Path::new("out.mp4"), &subs));
        assert!(
            args.starts_with("-hide_banner -loglevel error -y -i v.mp4 -i a0.mp4 -i a1.mp4 -i s0.vtt"),
            "{args}"
        );
        assert!(
            args.contains("-map 0:v -map 1:a -map 2:a -map 3:s -c copy -c:s mov_text"),
            "{args}"
        );
        assert!(args.contains("-metadata:s:a:0 title=Original Audio"), "{args}");
        assert!(args.contains("-metadata:s:a:1 language=tur"), "{args}");
        assert!(args.contains("-disposition:a:0 default"), "{args}");
        assert!(args.contains("-disposition:a:1 0"), "{args}");
        assert!(args.contains("-metadata:s:s:0 language=eng"), "{args}");
        assert!(args.ends_with("-progress pipe:1 -nostats -f mp4 out.mp4"), "{args}");
        let alone = text(&arguments(Path::new("v.ts"), &[], Path::new("o.mp4"), &[]));
        assert!(alone.contains("-map 0:v -map 0:a? -c copy -progress"), "{alone}");
    }

    #[test]
    fn reads_progress_reports() {
        let mut parser = ProgressParser::default();
        let lines = [
            "frame=10",
            "total_size=2048",
            "out_time_us=1500000",
            "speed=12.5x",
            "progress=continue",
        ];
        let reports: Vec<Progress> = lines.iter().filter_map(|l| parser.feed(l)).collect();
        assert_eq!(
            reports,
            [Progress {
                seconds: 1.5,
                bytes: 2048,
                speed: 12.5
            }]
        );
        assert_eq!(parser.feed("speed=N/A"), None);
        assert_eq!(parser.feed("progress=end").map(|p| p.speed), Some(12.5));
    }
}
