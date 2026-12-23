#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::request::RequestOptions;
use saganak_engine::FileSink;
use saganak_media::{Input, find, mux};
use saganak_net::{ClientConfig, HttpClient};
use saganak_stream::{Stream, StreamChoice, StreamDownloader, StreamHooks, StreamOptions, fetch_subtitle, load_stream};
use saganak_testkit::FileServer;

fn client() -> HttpClient {
    HttpClient::new(&ClientConfig {
        read_timeout: Duration::from_secs(10),
        ..ClientConfig::default()
    })
    .unwrap()
}

fn run(program: &Path, args: &[&str]) -> String {
    run_in(program, args, None)
}

/// ffmpeg's DASH muxer writes segments into its working folder, not next to the manifest.
fn run_in(program: &Path, args: &[&str], dir: Option<&Path>) -> String {
    let mut command = Command::new(program);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let out = command.args(args).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// Makes an HLS rendition of a generated clip in `dir/name/`: `list.m3u8` and its TS segments.
fn hls_track(ffmpeg: &Path, dir: &Path, name: &str, source: &[&str]) {
    let out = dir.join(name);
    std::fs::create_dir_all(&out).unwrap();
    let mut args = vec!["-hide_banner", "-loglevel", "error"];
    args.extend_from_slice(source);
    let list = out.join("list.m3u8");
    let pattern = out.join("seg%d.ts");
    args.extend_from_slice(&[
        "-f",
        "hls",
        "-hls_time",
        "2",
        "-hls_list_size",
        "0",
        "-hls_segment_filename",
        s(&pattern),
        s(&list),
    ]);
    run(ffmpeg, &args);
}

fn publish(server: &FileServer, dir: &Path) {
    for entry in walk(dir) {
        let path = entry.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
        server.put(&format!("/{path}"), std::fs::read(&entry).unwrap());
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// Downloads every track of the stream into its own file, then merges them like the app does.
async fn download_and_merge(ffmpeg: &Path, stream: &Stream, dir: &Path) -> PathBuf {
    let mut files = Vec::new();
    for (i, track) in stream.tracks().enumerate() {
        let file = dir.join(format!("track{i}.{}", track.media.extension));
        let sink = Arc::new(FileSink::open(&file, None).unwrap());
        let options = StreamOptions::new(4, dir.join(format!("segments{i}")));
        StreamDownloader::new(
            client(),
            track.media.clone(),
            RequestOptions::default(),
            sink,
            options,
            StreamHooks::default(),
        )
        .run()
        .await
        .unwrap();
        files.push(file);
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
    let mut subtitles = Vec::new();
    for (i, sub) in stream.subtitles.iter().enumerate() {
        let file = fetch_subtitle(&client(), sub, &RequestOptions::default(), &dir.join("film.part"), i)
            .await
            .unwrap();
        subtitles.push(Input {
            file,
            name: sub.label.clone(),
            language: sub.language.clone(),
        });
    }
    let output = dir.join("film.mp4");
    mux(ffmpeg, &files[0], &audio, &output, &subtitles, &[], |_| {})
        .await
        .unwrap();
    output
}

fn streams(ffmpeg: &Path, file: &Path) -> Vec<serde_json::Value> {
    let ffprobe = ffmpeg.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
    let json = run(
        &ffprobe,
        &["-v", "error", "-show_streams", "-show_format", "-of", "json", s(file)],
    );
    let info: serde_json::Value = serde_json::from_str(&json).unwrap();
    info["streams"].as_array().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chosen_dub_and_the_streams_own_subtitles_are_merged() {
    let Some(ffmpeg) = find(None) else {
        eprintln!("ffmpeg isn't on PATH; skipped");
        return;
    };
    let media = saganak_tempdir::tempdir().unwrap();
    let m = media.path();
    hls_track(
        &ffmpeg,
        m,
        "video",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=6:size=160x120:rate=10",
            "-c:v",
            "mpeg2video",
        ],
    );
    hls_track(
        &ffmpeg,
        m,
        "tr",
        &["-f", "lavfi", "-i", "sine=frequency=440:duration=6", "-c:a", "aac"],
    );
    hls_track(
        &ffmpeg,
        m,
        "orig",
        &["-f", "lavfi", "-i", "sine=frequency=660:duration=6", "-c:a", "aac"],
    );
    std::fs::write(m.join("sub1.vtt"), "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nMerhaba\n").unwrap();
    std::fs::write(m.join("sub2.vtt"), "WEBVTT\n\n00:00:05.000 --> 00:00:05.500\nDunya\n").unwrap();
    std::fs::write(
        m.join("subs.m3u8"),
        "#EXTM3U\n#EXTINF:4,\nsub1.vtt\n#EXTINF:4,\nsub2.vtt\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    std::fs::write(
        m.join("master.m3u8"),
        "#EXTM3U\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Turkish\",LANGUAGE=\"tr\",DEFAULT=YES,URI=\"tr/list.m3u8\"\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Original Audio\",URI=\"orig/list.m3u8\"\n\
         #EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"s\",NAME=\"Türkçe\",LANGUAGE=\"tr\",DEFAULT=YES,URI=\"subs.m3u8\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=500000,RESOLUTION=160x120,AUDIO=\"a\",SUBTITLES=\"s\"\nvideo/list.m3u8\n",
    )
    .unwrap();
    let server = FileServer::start().await;
    publish(&server, m);
    let url = format!("{}/master.m3u8", server.base());
    let offered = load_stream(
        &client(),
        &url,
        &RequestOptions::default(),
        true,
        &StreamChoice::default(),
    )
    .await
    .unwrap()
    .unwrap()
    .subtitle_options;
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].label.as_deref(), Some("Türkçe"));
    let choice = StreamChoice {
        audio: Some(vec!["Original Audio".into()]),
        subtitles: offered,
        ..StreamChoice::default()
    };
    let stream = load_stream(&client(), &url, &RequestOptions::default(), true, &choice)
        .await
        .unwrap()
        .unwrap();
    let work = saganak_tempdir::tempdir().unwrap();
    let output = download_and_merge(&ffmpeg, &stream, work.path()).await;

    let list = streams(&ffmpeg, &output);
    let kinds: Vec<&str> = list.iter().map(|s| s["codec_type"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["video", "audio", "subtitle"]);
    assert_eq!(list[1]["tags"]["handler_name"].as_str(), Some("Original Audio"));
    assert_eq!(list[2]["tags"]["language"].as_str(), Some("tur"));
    let srt = run(
        &ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            s(&output),
            "-map",
            "0:s",
            "-f",
            "srt",
            "-",
        ],
    );
    assert!(
        srt.contains("Merhaba") && srt.contains("Dunya") && srt.contains("00:00:05,000"),
        "{srt}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dash_tracks_are_merged() {
    let Some(ffmpeg) = find(None) else {
        eprintln!("ffmpeg isn't on PATH; skipped");
        return;
    };
    let media = saganak_tempdir::tempdir().unwrap();
    let m = media.path();
    let mut args = vec!["-hide_banner", "-loglevel", "error"];
    args.extend_from_slice(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=duration=8:size=160x120:rate=10",
        "-f",
        "lavfi",
        "-i",
        "sine=duration=8",
        "-c:v",
        "mpeg4",
        "-c:a",
        "aac",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-f",
        "dash",
        "-seg_duration",
        "2",
        "-use_template",
        "1",
        "-use_timeline",
        "0",
        "manifest.mpd",
    ]);
    run_in(&ffmpeg, &args, Some(m));
    let server = FileServer::start().await;
    publish(&server, m);
    let url = format!("{}/manifest.mpd", server.base());
    let stream = load_stream(
        &client(),
        &url,
        &RequestOptions::default(),
        true,
        &StreamChoice::default(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(stream.dash && stream.audio.len() == 1);
    let work = saganak_tempdir::tempdir().unwrap();
    let output = download_and_merge(&ffmpeg, &stream, work.path()).await;
    let list = streams(&ffmpeg, &output);
    let kinds: Vec<&str> = list.iter().map(|s| s["codec_type"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["video", "audio"]);
    let duration: f64 = run(
        &ffmpeg.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" }),
        &[
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
            s(&output),
        ],
    )
    .trim()
    .parse()
    .unwrap();
    assert!((7.5..=8.6).contains(&duration), "duration: {duration}");
}
