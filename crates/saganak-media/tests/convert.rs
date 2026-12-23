#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use saganak_domain::output::Container;
use saganak_media::{Conversion, Encoders, Source, convert, find};

fn ffmpeg_run(ffmpeg: &Path, args: &[&str]) {
    let status = Command::new(ffmpeg).args(args).status().unwrap();
    assert!(status.success(), "ffmpeg {args:?}");
}

/// The duration ffmpeg reports for `file`, in seconds.
fn duration(ffmpeg: &Path, file: &Path) -> f64 {
    let out = Command::new(ffmpeg)
        .arg("-hide_banner")
        .arg("-i")
        .arg(file)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    let at = text.find("Duration: ").unwrap() + 10;
    let parts: Vec<f64> = text[at..at + 11].split(':').map(|p| p.parse().unwrap()).collect();
    parts[0] * 3600.0 + parts[1] * 60.0 + parts[2]
}

fn job(video: &Path, output: &Path, container: Container) -> Conversion {
    Conversion {
        main: Source::new(video),
        audio: Vec::new(),
        subtitles: Vec::new(),
        output: output.to_path_buf(),
        container,
        audio_bitrate: None,
        clip: None,
        cover: None,
        drop_chapters: false,
    }
}

/// An 8-second test video and a cover picture.
fn samples(ffmpeg: &Path, dir: &Path) -> (PathBuf, PathBuf) {
    let video = dir.join("v.mp4");
    let cover = dir.join("c.jpg");
    ffmpeg_run(
        ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=8:size=320x240:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=8",
            "-c:v",
            "libx264",
            "-g",
            "25",
            "-c:a",
            "aac",
            "-shortest",
            video.to_str().unwrap(),
        ],
    );
    ffmpeg_run(
        ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:size=64x64",
            "-frames:v",
            "1",
            cover.to_str().unwrap(),
        ],
    );
    (video, cover)
}

/// Runs only where a full ffmpeg is installed.
#[tokio::test]
async fn cuts_and_converts_with_a_real_ffmpeg() {
    let Some(ffmpeg) = find(std::env::var_os("SAGANAK_FFMPEG").as_deref().map(Path::new)) else {
        return;
    };
    let encoders = Encoders::of(&ffmpeg).await;
    if !encoders.mp3 || !encoders.h264 || !encoders.aac {
        return;
    }
    let dir = saganak_tempdir::tempdir().unwrap();
    let (video, cover) = samples(&ffmpeg, dir.path());

    let quick = dir.path().join("part.mp4");
    let mut reports = 0;
    convert(
        &ffmpeg,
        &Conversion {
            audio_bitrate: None,
            clip: Some((2.0, 5.0, false)),
            cover: None,
            ..job(&video, &quick, Container::Mp4)
        },
        |_| reports += 1,
    )
    .await
    .unwrap();
    assert!(reports > 0);
    assert!(
        (duration(&ffmpeg, &quick) - 3.0).abs() < 1.1,
        "{}",
        duration(&ffmpeg, &quick)
    );

    let precise = dir.path().join("exact.mkv");
    convert(
        &ffmpeg,
        &Conversion {
            audio_bitrate: None,
            clip: Some((2.3, 4.7, true)),
            cover: None,
            ..job(&video, &precise, Container::Mkv)
        },
        |_| {},
    )
    .await
    .unwrap();
    assert!(
        (duration(&ffmpeg, &precise) - 2.4).abs() < 0.2,
        "{}",
        duration(&ffmpeg, &precise)
    );

    let song = dir.path().join("song.mp3");
    convert(
        &ffmpeg,
        &Conversion {
            audio_bitrate: Some(192),
            clip: None,
            cover: Some(cover),
            ..job(&video, &song, Container::Mp3)
        },
        |_| {},
    )
    .await
    .unwrap();
    let probe = Command::new(&ffmpeg)
        .arg("-hide_banner")
        .arg("-i")
        .arg(&song)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&probe.stderr);
    assert!(text.contains("Audio: mp3") && text.contains("attached pic"), "{text}");
    assert!((duration(&ffmpeg, &song) - 8.0).abs() < 0.5);
}
