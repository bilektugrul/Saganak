#![allow(
    clippy::unwrap_used,
    clippy::format_push_string,
    clippy::case_sensitive_file_extension_comparisons
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use saganak_domain::request::RequestOptions;
use saganak_engine::MemorySink;
use saganak_net::{ClientConfig, HttpClient};
use saganak_stream::{LiveEnd, LiveProgress, LiveRecorder};
use saganak_testkit::{FileServer, Reply};
use tokio::sync::watch;

fn client() -> HttpClient {
    HttpClient::new(&ClientConfig::default()).unwrap()
}

fn segment(n: u64) -> Vec<u8> {
    format!("[segment {n}]").into_bytes()
}

/// A live playlist whose window moves forward one segment every time it is read; `end` closes it.
fn serve(server: &FileServer, reads: Arc<AtomicU64>, end: Option<u64>) {
    server.route("/live/", move |path, _| {
        if path.ends_with(".m3u8") {
            let first = reads.fetch_add(1, Ordering::SeqCst) + 10;
            let mut text = format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:{first}\n");
            let last = end.map_or(first + 4, |e| (first + 4).min(e));
            for n in first..=last {
                text.push_str(&format!("#EXTINF:1.0,\nseg{n}.ts\n"));
            }
            if end.is_some_and(|e| first + 4 >= e) {
                text.push_str("#EXT-X-ENDLIST\n");
            }
            return Reply::ok(text.into_bytes());
        }
        let n: u64 = path
            .trim_start_matches("/live/seg")
            .trim_end_matches(".ts")
            .parse()
            .unwrap();
        Reply::ok(segment(n))
    });
}

fn make(server: &FileServer, sink: &Arc<MemorySink>, limit: Option<Duration>) -> (LiveRecorder, Arc<LiveProgress>) {
    let progress = Arc::new(LiveProgress::default());
    let recorder = LiveRecorder {
        client: client(),
        url: format!("{}/live/index.m3u8", server.base()),
        request: RequestOptions::default(),
        sink: Arc::clone(sink) as _,
        progress: Arc::clone(&progress),
        throttles: Vec::new(),
        limit,
        network: None,
    };
    (recorder, progress)
}

#[tokio::test]
async fn records_new_segments_in_order_until_the_broadcast_ends() {
    let server = FileServer::start().await;
    serve(&server, Arc::new(AtomicU64::new(0)), Some(18));
    let sink = Arc::new(MemorySink::with_bytes(Vec::new()));
    let (recorder, progress) = make(&server, &sink, None);
    let (_stop, rx) = watch::channel(false);
    let end = tokio::time::timeout(Duration::from_secs(60), recorder.record(rx))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(end, LiveEnd::Ended);
    let expected: Vec<u8> = (12..=18).flat_map(segment).collect();
    assert_eq!(
        sink.bytes(),
        expected,
        "starts three segments before the edge, no gaps or repeats"
    );
    assert_eq!(progress.segments.load(Ordering::Relaxed), 7);
    assert_eq!(progress.millis.load(Ordering::Relaxed), 7000);
}

#[tokio::test]
async fn stops_when_told_and_at_the_time_limit() {
    let server = FileServer::start().await;
    serve(&server, Arc::new(AtomicU64::new(0)), None);
    let sink = Arc::new(MemorySink::with_bytes(Vec::new()));
    let (recorder, _) = make(&server, &sink, Some(Duration::from_secs(5)));
    let (_stop, rx) = watch::channel(false);
    let end = tokio::time::timeout(Duration::from_secs(60), recorder.record(rx))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(end, LiveEnd::Limit);
    let expected: Vec<u8> = (12..=16).flat_map(segment).collect();
    assert_eq!(sink.bytes(), expected);

    let sink = Arc::new(MemorySink::with_bytes(Vec::new()));
    let (recorder, progress) = make(&server, &sink, None);
    let (stop, rx) = watch::channel(false);
    let task = tokio::spawn(async move { recorder.record(rx).await });
    let started = Instant::now();
    while progress.segments.load(Ordering::Relaxed) < 4 {
        assert!(!task.is_finished() && started.elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop.send(true).unwrap();
    let end = tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(end, LiveEnd::Stopped);
}

#[tokio::test]
async fn a_held_recording_asks_for_nothing() {
    let server = FileServer::start().await;
    serve(&server, Arc::new(AtomicU64::new(0)), None);
    let sink = Arc::new(MemorySink::with_bytes(Vec::new()));
    let (mut recorder, _) = make(&server, &sink, None);
    let (_gate, closed) = watch::channel(false);
    recorder.network = Some(closed);
    let (stop, rx) = watch::channel(false);
    // The recorder is asked first, so without the gate it would be on its way to the playlist by now.
    let (end, _) = tokio::join!(recorder.record(rx), async { stop.send_replace(true) });
    assert_eq!(end.unwrap(), LiveEnd::Stopped);
    assert_eq!(server.hits(), 0);
}

#[tokio::test]
async fn a_recording_held_for_a_while_goes_on_at_the_edge() {
    let server = FileServer::start().await;
    let reads = Arc::new(AtomicU64::new(0));
    let (gate, on) = watch::channel(true);
    let gate = Arc::new(gate);
    let closing = Arc::clone(&gate);
    server.route("/live/seg12.ts", move |_, _| {
        closing.send_replace(false);
        Reply::ok(segment(12))
    });
    serve(&server, Arc::clone(&reads), None);
    let sink = Arc::new(MemorySink::with_bytes(Vec::new()));
    let (mut recorder, progress) = make(&server, &sink, Some(Duration::from_secs(2)));
    recorder.network = Some(on);
    let (_stop, rx) = watch::channel(false);
    let reopening = async {
        while progress.segments.load(Ordering::Relaxed) == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        reads.store(20, Ordering::SeqCst);
        gate.send_replace(true);
    };
    let recording = async { tokio::join!(recorder.record(rx), reopening) };
    let (end, ()) = tokio::time::timeout(Duration::from_secs(30), recording).await.unwrap();
    assert_eq!(end.unwrap(), LiveEnd::Limit);
    let expected: Vec<u8> = [12, 30].into_iter().flat_map(segment).collect();
    assert_eq!(sink.bytes(), expected, "what was broadcast meanwhile is left out");
}
