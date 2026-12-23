#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use saganak_media::{Faststart, Input, find, mux, rewrite};

fn ffmpeg() -> Option<PathBuf> {
    let found = find(None);
    if found.is_none() {
        eprintln!("ffmpeg isn't on PATH; skipped");
    }
    found
}

fn run(program: &Path, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn probe(ffmpeg: &Path, file: &Path) -> serde_json::Value {
    let ffprobe = ffmpeg.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
    let json = run(
        &ffprobe,
        &[
            "-v",
            "error",
            "-show_streams",
            "-show_chapters",
            "-show_format",
            "-of",
            "json",
            path(file),
        ],
    );
    serde_json::from_str(&json).unwrap()
}

#[test]
fn faststart_keeps_the_same_frames() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let dir = saganak_tempdir::tempdir().unwrap();
    let input = dir.path().join("in.mp4");
    run(
        &ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=3:size=320x240:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=3",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-shortest",
            path(&input),
        ],
    );
    let output = dir.path().join("out.mp4");
    assert_eq!(rewrite(&input, &output, |_| {}).unwrap(), Faststart::Rewritten);
    let frames = |f: &Path| {
        run(
            &ffmpeg,
            &[
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                path(f),
                "-map",
                "0",
                "-f",
                "framemd5",
                "-",
            ],
        )
    };
    assert_eq!(frames(&input), frames(&output));
}

#[tokio::test]
async fn dubs_and_subtitles_are_merged_with_names_and_languages() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let dir = saganak_tempdir::tempdir().unwrap();
    let d = dir.path();
    let make = |name: &str, args: &[&str]| {
        let file = d.join(name);
        let mut all = vec!["-hide_banner", "-loglevel", "error"];
        all.extend_from_slice(args);
        all.push(path(&file));
        run(&ffmpeg, &all);
        file
    };
    let video = make(
        "v.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=160x120:rate=10",
            "-c:v",
            "mpeg4",
        ],
    );
    let original = make(
        "a0.m4a",
        &["-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-c:a", "aac"],
    );
    let dub = make(
        "a1.m4a",
        &["-f", "lavfi", "-i", "sine=frequency=660:duration=2", "-c:a", "aac"],
    );
    let vtt = d.join("s.vtt");
    std::fs::write(&vtt, "WEBVTT\n\n00:00:00.500 --> 00:00:01.500\nMerhaba\n").unwrap();
    let srt = d.join("s.srt");
    std::fs::write(&srt, "1\n00:00:00,500 --> 00:00:01,500\nHello\n").unwrap();
    let output = d.join("out.mp4");
    let audio = [
        Input {
            file: original,
            name: Some("Original Audio".into()),
            language: None,
        },
        Input {
            file: dub,
            name: Some("Türkçe".into()),
            language: Some("tr".into()),
        },
    ];
    let subtitles = [
        Input {
            file: vtt,
            name: Some("Türkçe".into()),
            language: Some("tr".into()),
        },
        Input {
            file: srt,
            name: Some("English".into()),
            language: Some("en".into()),
        },
    ];
    let mut reports = 0;
    let chapter = |start_ms, title: &str| saganak_domain::output::Chapter {
        start_ms,
        end_ms: start_ms + 1000,
        title: title.into(),
    };
    let chapters = [chapter(0, "Giriş"), chapter(1000, "Son")];
    mux(&ffmpeg, &video, &audio, &output, &subtitles, &chapters, |_| {
        reports += 1;
    })
    .await
    .unwrap();
    assert!(reports > 0, "progress was reported");
    let info = probe(&ffmpeg, &output);
    let streams = info["streams"].as_array().unwrap();
    let kinds: Vec<&str> = streams.iter().map(|s| s["codec_type"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        ["video", "audio", "audio", "subtitle", "subtitle", "data"],
        "data holds the chapters"
    );
    let tag = |i: usize, key: &str| streams[i]["tags"][key].as_str().map(str::to_owned);
    assert_eq!(tag(1, "handler_name").as_deref(), Some("Original Audio"));
    assert_eq!(tag(2, "language").as_deref(), Some("tur"));
    assert_eq!(tag(4, "language").as_deref(), Some("eng"));
    assert_eq!(streams[3]["codec_name"].as_str(), Some("mov_text"));
    assert_eq!(streams[1]["disposition"]["default"].as_i64(), Some(1));
    assert_eq!(streams[2]["disposition"]["default"].as_i64(), Some(0));
    let titles: Vec<&str> = info["chapters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["tags"]["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Giriş", "Son"]);
    assert!(!output.with_extension("chapters.txt").exists());
}

#[tokio::test]
async fn a_failed_merge_reports_ffmpegs_error() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let dir = saganak_tempdir::tempdir().unwrap();
    let missing = dir.path().join("missing.ts");
    let error = mux(&ffmpeg, &missing, &[], &dir.path().join("o.mp4"), &[], &[], |_| {})
        .await
        .unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("could not merge") && text.contains("missing.ts"),
        "{text}"
    );
}
