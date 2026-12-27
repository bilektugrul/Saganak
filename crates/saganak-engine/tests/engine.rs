#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use saganak_domain::request::RequestOptions;
use saganak_domain::segments::SegmentState;
use saganak_engine::{
    DownloadSpec, DownloaderOptions, EngineEvent, FileSink, Hooks, KnownLimit, MemorySink, Patience,
    SegmentedDownloader, Sink, Throttle,
};
use saganak_net::{ClientConfig, DownloadError, HttpClient, ProbeResult, Prober};
use saganak_testkit::{Config, Fault, TestServer, sample_data};

const SIZE: usize = 3 * 1024 * 1024 + 123;
const KB: u64 = 1024;

fn client() -> HttpClient {
    HttpClient::new(&ClientConfig {
        read_timeout: Duration::from_secs(10),
        ..ClientConfig::default()
    })
    .unwrap()
}

fn data() -> Vec<u8> {
    sample_data(SIZE)
}

async fn server(config: Config) -> TestServer {
    TestServer::start(data(), config).await
}

async fn probe(s: &TestServer) -> ProbeResult {
    Prober::new(client())
        .probe(&s.url(), &RequestOptions::default())
        .await
        .unwrap()
}

fn spec(p: &ProbeResult, connections: u16) -> DownloadSpec {
    DownloadSpec {
        etag: p.etag.clone(),
        last_modified: p.last_modified.clone(),
        connections,
        min_split: 64 * KB,
        max_retries: 5,
        ..DownloadSpec::new(&p.final_url, p.content_length, p.resume_support)
    }
}

type Events = Arc<Mutex<Vec<EngineEvent>>>;

fn recording() -> (Hooks, Events) {
    let events: Events = Arc::default();
    let sink = Arc::clone(&events);
    (
        Hooks {
            on_event: Box::new(move |e| sink.lock().unwrap().push(e.clone())),
            ..Hooks::default()
        },
        events,
    )
}

fn downloader(spec: DownloadSpec, initial: &[SegmentState], sink: Arc<dyn Sink>) -> SegmentedDownloader {
    SegmentedDownloader::new(
        client(),
        spec,
        initial,
        sink,
        DownloaderOptions::default(),
        Hooks::default(),
    )
}

async fn until(what: &str, reached: impl Fn() -> bool) {
    let started = Instant::now();
    while !reached() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "waited too long for {what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn multi_segment_download_is_byte_exact() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(1),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let sink = Arc::new(MemorySink::default());
    let result = downloader(spec(&p, 8), &[], sink.clone()).run().await.unwrap();
    assert_eq!(sink.bytes(), data());
    assert!(result.iter().all(SegmentState::is_done));
    assert!(s.range_requests() >= 8, "many connections: {}", s.range_requests());
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_with_a_browser_handshake_from_servers_that_want_one() {
    let s = server(Config {
        need_browser: true,
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    assert!(p.browser_tls);
    let mut spec = spec(&p, 4);
    spec.options.browser_tls = true;
    let sink = Arc::new(MemorySink::default());
    downloader(spec, &[], sink.clone()).run().await.unwrap();
    assert_eq!(sink.bytes(), data());
}

#[tokio::test(flavor = "multi_thread")]
async fn bounded_ranges_are_downloaded_in_slices_that_shrink_on_pages() {
    let s = server(Config {
        bounded_only: Some(256 * KB),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    assert!(p.bounded_ranges);
    let sink = Arc::new(MemorySink::default());
    let sliced = DownloadSpec {
        bounded_chunk: Some(200 * KB),
        ..spec(&p, 3)
    };
    downloader(sliced, &[], sink.clone()).run().await.unwrap();
    assert_eq!(sink.bytes(), data());

    let strict = server(Config {
        bounded_only: Some(1536 * KB),
        ..Config::default()
    })
    .await;
    let p = probe(&strict).await;
    let (hooks, events) = recording();
    let sink = Arc::new(MemorySink::default());
    let big = DownloadSpec {
        bounded_chunk: Some(4 << 20),
        ..spec(&p, 1)
    };
    SegmentedDownloader::new(client(), big, &[], sink.clone(), DownloaderOptions::default(), hooks)
        .run()
        .await
        .unwrap();
    assert_eq!(sink.bytes(), data());
    let sizes: Vec<u64> = events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ChunkShrunk(s) => Some(*s),
            _ => None,
        })
        .collect();
    assert!(sizes.last().is_some_and(|s| *s <= 1536 * KB), "{sizes:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_limits_are_detected_and_the_download_completes() {
    for status in [429, 503, 403] {
        let s = server(Config {
            chunk_delay: Duration::from_millis(2),
            max_concurrent: Some(2),
            limit_status: status,
            ..Config::default()
        })
        .await;
        let p = probe(&s).await;
        s.wait_idle().await;
        let (hooks, events) = recording();
        let sink = Arc::new(MemorySink::default());
        let d = SegmentedDownloader::new(
            client(),
            spec(&p, 8),
            &[],
            sink.clone(),
            DownloaderOptions::default(),
            hooks,
        );
        d.run().await.unwrap();
        assert_eq!(sink.bytes(), data(), "HTTP {status}");
        assert_eq!(d.server_connection_limit(), 2, "HTTP {status}");
        assert!(s.refused() > 0, "HTTP {status}");
        let last_limit = events.lock().unwrap().iter().rev().find_map(|e| match e {
            EngineEvent::ServerLimit { limit, .. } => Some(*limit),
            _ => None,
        });
        assert_eq!(last_limit, Some(2));
        assert!(s.peak_concurrent() <= 2);
    }
}

/// Downloads with four connections from a server known to allow one, and returns the events.
async fn run_past_a_known_limit(s: &TestServer, old: bool) -> Vec<EngineEvent> {
    let p = probe(s).await;
    s.wait_idle().await;
    let (hooks, events) = recording();
    let options = DownloaderOptions {
        raise_after: Duration::from_millis(300),
        ..DownloaderOptions::default()
    };
    let limited = DownloadSpec {
        max_connections: Some(KnownLimit { most: 1, old }),
        ..spec(&p, 4)
    };
    let sink = Arc::new(MemorySink::default());
    SegmentedDownloader::new(client(), limited, &[], sink.clone(), options, hooks)
        .run()
        .await
        .unwrap();
    assert_eq!(sink.bytes(), data());
    let events = events.lock().unwrap();
    events
        .iter()
        .filter(|e| matches!(e, EngineEvent::LimitRaised { .. } | EngineEvent::ServerLimit { .. }))
        .cloned()
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_limit_rises_while_the_server_allows_it() {
    let slow = Config {
        chunk_delay: Duration::from_millis(60),
        ..Config::default()
    };
    let open = async {
        let open = server(slow.clone()).await;
        let events = run_past_a_known_limit(&open, true).await;
        assert!(open.peak_concurrent() >= 2, "{}", open.peak_concurrent());
        assert!(
            matches!(events[..], [EngineEvent::LimitRaised { limit: 2.., .. }]),
            "{events:?}"
        );
    };
    let two = async {
        let two = server(Config {
            max_concurrent: Some(2),
            ..slow.clone()
        })
        .await;
        let events = run_past_a_known_limit(&two, true).await;
        assert!(
            matches!(events[..], [EngineEvent::ServerLimit { limit: 2, .. }]),
            "{events:?}"
        );
        assert!(two.refused() <= 4, "refused: {}", two.refused());
    };
    let fresh = async {
        let fresh = server(Config {
            chunk_delay: Duration::from_millis(20),
            ..Config::default()
        })
        .await;
        assert_eq!(run_past_a_known_limit(&fresh, false).await, Vec::new());
        assert_eq!(fresh.peak_concurrent(), 1);
    };
    tokio::join!(open, two, fresh);
}

#[tokio::test(flavor = "multi_thread")]
async fn others_take_the_work_of_a_connection_that_slows_down() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(30),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    s.wait_idle().await;
    s.restart_replies();
    // Alone, the slow reply would need over half a minute for its part.
    s.set(|c| c.faults = vec![(2, Fault::SlowAfter(200 * 1024, Duration::from_secs(1)))]);
    let sink = Arc::new(MemorySink::default());
    let started = Instant::now();
    downloader(spec(&p, 4), &[], sink.clone()).run().await.unwrap();
    assert_eq!(sink.bytes(), data());
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
}

const IMPATIENT: Patience = Patience {
    among_others: Duration::from_secs(1),
    alone: Duration::from_secs(2),
};

/// Downloads while the replies in `quiet` stop sending after 128 KB, and returns how often a part was asked for again
/// because of that. The connections' own timeout is 10 seconds.
async fn run_with_quiet_replies(s: &TestServer, connections: u16, quiet: std::ops::Range<usize>) -> usize {
    let p = probe(s).await;
    s.wait_idle().await;
    s.restart_replies();
    s.set(|c| c.faults = quiet.map(|n| (n, Fault::StallAfter(128 * 1024))).collect());
    let (hooks, events) = recording();
    let options = DownloaderOptions {
        patience: IMPATIENT,
        ..DownloaderOptions::default()
    };
    let sink = Arc::new(MemorySink::default());
    let started = Instant::now();
    SegmentedDownloader::new(client(), spec(&p, connections), &[], sink.clone(), options, hooks)
        .run()
        .await
        .unwrap();
    assert_eq!(sink.bytes(), data());
    let took = started.elapsed();
    let events = events.lock().unwrap();
    assert!(took < Duration::from_secs(9), "{took:?}: {events:?}");
    events
        .iter()
        .filter(|e| matches!(e, EngineEvent::SegmentRetry { message, .. } if message.contains("quiet")))
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_connection_is_asked_again() {
    let slow = Config {
        chunk_delay: Duration::from_millis(30),
        ..Config::default()
    };
    let one = async {
        let s = server(slow.clone()).await;
        assert!(run_with_quiet_replies(&s, 4, 2..3).await >= 1);
    };
    let limited = async {
        let s = server(Config {
            max_concurrent: Some(4),
            ..slow.clone()
        })
        .await;
        assert!(run_with_quiet_replies(&s, 4, 2..3).await >= 1);
        assert!(s.peak_concurrent() <= 4);
    };
    let all = async {
        let s = server(slow.clone()).await;
        assert!(run_with_quiet_replies(&s, 4, 0..4).await >= 1);
    };
    let alone = async {
        let s = server(Config {
            chunk_delay: Duration::from_millis(5),
            ..Config::default()
        })
        .await;
        assert!(run_with_quiet_replies(&s, 1, 0..1).await >= 1);
    };
    tokio::join!(one, limited, all, alone);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_connection_is_kept_when_the_file_cant_resume() {
    let s = server(Config {
        support_range: false,
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    s.wait_idle().await;
    s.restart_replies();
    s.set(|c| c.faults = vec![(0, Fault::StallAfter(1 << 20))]);
    let options = DownloaderOptions {
        patience: IMPATIENT,
        ..DownloaderOptions::default()
    };
    let before = s.requests().len();
    let d = SegmentedDownloader::new(
        client(),
        spec(&p, 4),
        &[],
        Arc::new(MemorySink::default()),
        options,
        Hooks::default(),
    );
    let ended = tokio::time::timeout(Duration::from_secs(5), d.run()).await;
    assert!(ended.is_err(), "{ended:?}");
    assert_eq!(s.requests().len(), before + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_limit_answered_with_a_redirect_to_a_locked_page() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(2),
        max_concurrent: Some(5),
        limit_status: 423,
        limit_redirect: Some("/423".into()),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    s.wait_idle().await;
    let sink = Arc::new(MemorySink::default());
    let d = downloader(spec(&p, 8), &[], sink.clone());
    d.run().await.unwrap();
    assert_eq!(sink.bytes(), data());
    assert!(s.refused() > 0);
    assert!((1..=5).contains(&d.server_connection_limit()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_slowing_ranges_is_downloaded_over_the_plain_stream() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(5),
        ranged_chunk_delay: Duration::from_millis(150),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let before = s.range_requests();
    let (hooks, events) = recording();
    let sink = Arc::new(MemorySink::default());
    let d = SegmentedDownloader::new(
        client(),
        spec(&p, 4),
        &[],
        sink.clone(),
        DownloaderOptions::default(),
        hooks,
    );
    tokio::time::timeout(Duration::from_secs(15), d.run())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sink.bytes(), data());
    let throttled = events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, EngineEvent::RangeThrottled { .. }))
        .count();
    assert_eq!(throttled, 1);
    assert!(
        s.range_requests() - before <= 3,
        "ranged requests: {}",
        s.range_requests() - before
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_plain_first_request_keeps_segmenting_on_normal_servers() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(5),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let (hooks, events) = recording();
    let sink = Arc::new(MemorySink::default());
    SegmentedDownloader::new(
        client(),
        spec(&p, 4),
        &[],
        sink.clone(),
        DownloaderOptions::default(),
        hooks,
    )
    .run()
    .await
    .unwrap();
    assert_eq!(sink.bytes(), data());
    assert!(
        !events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, EngineEvent::RangeThrottled { .. }))
    );
    assert!(s.peak_concurrent() >= 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limited_server_keeps_allowed_connections_and_grows_their_parts() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(10),
        max_concurrent: Some(2),
        limit_retry_after_secs: Some(1860),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    s.wait_idle().await;
    let sink = Arc::new(MemorySink::default());
    // Waiting out the 31-minute Retry-After before retrying would time this out.
    tokio::time::timeout(
        Duration::from_secs(20),
        downloader(spec(&p, 8), &[], sink.clone()).run(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(sink.bytes(), data());
    assert!(s.peak_concurrent() <= 2);
    // Six connections too many, each refused twice at most.
    assert!(s.refused() <= 12, "refused: {}", s.refused());
    assert!(s.range_requests() <= 6, "ranged: {}", s.range_requests());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limited_server_hands_waiting_parts_to_running_connections_at_once() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(10),
        max_concurrent: Some(2),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    s.wait_idle().await;
    let snapshots: Arc<Mutex<Vec<Vec<SegmentState>>>> = Arc::default();
    let recorder = Arc::clone(&snapshots);
    let hooks = Hooks {
        on_checkpoint: Box::new(move |s| recorder.lock().unwrap().push(s.to_vec())),
        ..Hooks::default()
    };
    let options = DownloaderOptions {
        checkpoint_interval: Duration::from_millis(50),
        ..DownloaderOptions::default()
    };
    let sink = Arc::new(MemorySink::default());
    let d = SegmentedDownloader::new(client(), spec(&p, 8), &[], sink.clone(), options, hooks);
    tokio::time::timeout(Duration::from_secs(30), d.run())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sink.bytes(), data());
    let size = SIZE as u64;
    let snaps = snapshots.lock().unwrap();
    let first_half: Vec<&Vec<SegmentState>> = snaps
        .iter()
        .filter(|snap| (size / 4..size / 2).contains(&snap.iter().map(SegmentState::downloaded).sum::<u64>()))
        .collect();
    assert!(
        first_half.iter().any(|snap| {
            let first_started = snap
                .iter()
                .filter(|s| s.position > s.start)
                .map(|s| s.start)
                .min()
                .unwrap_or(u64::MAX);
            !snap.iter().any(|s| s.position == s.start && s.start > first_started)
        }),
        "a part always waited behind a running connection: {:?}",
        first_half.last()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_connection_takes_the_part_closest_to_finishing() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(1),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let n = SIZE as u64;
    let q = n / 4;
    let initial = [
        SegmentState {
            start: 0,
            end: Some(q - 1),
            position: 10,
        },
        SegmentState {
            start: q,
            end: Some(2 * q - 1),
            position: 2 * q - 100,
        },
        SegmentState {
            start: 2 * q,
            end: Some(3 * q - 1),
            position: 2 * q + 50,
        },
        SegmentState {
            start: 3 * q,
            end: Some(n - 1),
            position: 3 * q,
        },
    ];
    let sink = Arc::new(MemorySink::with_bytes(data()));
    let (hooks, events) = recording();
    SegmentedDownloader::new(
        client(),
        spec(&p, 1),
        &initial,
        sink.clone(),
        DownloaderOptions::default(),
        hooks,
    )
    .run()
    .await
    .unwrap();
    assert_eq!(sink.bytes(), data());
    let first = events.lock().unwrap().iter().find_map(|e| match e {
        EngineEvent::ConnectionOpened { segment, .. } => Some(*segment),
        _ => None,
    });
    assert_eq!(first, Some(q));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_clearance_cookie_lets_the_download_through() {
    let s = server(Config {
        clearance_cookie: Some("cf_clearance=ok".into()),
        ..Config::default()
    })
    .await;
    let options = RequestOptions {
        cookies: Some("a=1; cf_clearance=ok".into()),
        ..RequestOptions::default()
    };
    let p = Prober::new(client()).probe(&s.url(), &options).await.unwrap();
    let sink = Arc::new(MemorySink::default());
    downloader(DownloadSpec { options, ..spec(&p, 4) }, &[], sink.clone())
        .run()
        .await
        .unwrap();
    assert_eq!(sink.bytes(), data());
}

#[tokio::test(flavor = "multi_thread")]
async fn no_limit_is_reported_when_the_server_accepts_all() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(1),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let d = downloader(spec(&p, 8), &[], Arc::new(MemorySink::default()));
    d.run().await.unwrap();
    assert_eq!(d.server_connection_limit(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn dynamic_splitting_hands_work_to_idle_connections() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(2),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let initial = [SegmentState {
        start: 0,
        end: Some(SIZE as u64 - 1),
        position: 0,
    }];
    let sink = Arc::new(MemorySink::default());
    let result = downloader(spec(&p, 6), &initial, sink.clone()).run().await.unwrap();
    assert_eq!(sink.bytes(), data());
    assert!(result.len() >= 4, "parts: {}", result.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn recovers_from_dropped_connections() {
    let s = server(Config {
        cut_after_bytes: Some(50_000),
        cut_responses: 6,
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let sink = Arc::new(MemorySink::default());
    downloader(spec(&p, 4), &[], sink.clone()).run().await.unwrap();
    assert_eq!(sink.bytes(), data());
}

/// Runs the download until a checkpoint holds some of its bytes, then drops it.
async fn run_until_saved(d: &SegmentedDownloader, saved: &Mutex<Vec<SegmentState>>) {
    let some = async {
        while saved.lock().unwrap().iter().all(|s| s.downloaded() == 0) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        ended = d.run() => panic!("ended before a checkpoint: {ended:?}"),
        waited = tokio::time::timeout(Duration::from_secs(20), some) => waited.unwrap(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pauses_and_resumes_from_the_last_checkpoint() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(40),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let dir = saganak_tempdir::tempdir().unwrap();
    let path = dir.path().join("a.part");
    let saved: Arc<Mutex<Vec<SegmentState>>> = Arc::default();
    {
        let recorder = Arc::clone(&saved);
        let hooks = Hooks {
            on_checkpoint: Box::new(move |s| *recorder.lock().unwrap() = s.to_vec()),
            ..Hooks::default()
        };
        let options = DownloaderOptions {
            checkpoint_interval: Duration::from_millis(100),
            ..DownloaderOptions::default()
        };
        let sink = Arc::new(FileSink::open(&path, p.content_length).unwrap());
        let d = SegmentedDownloader::new(client(), spec(&p, 4), &[], sink, options, hooks);
        run_until_saved(&d, &saved).await;
    }
    let saved = saved.lock().unwrap().clone();
    let partial: u64 = saved.iter().map(SegmentState::downloaded).sum();
    assert!(partial > 0 && partial < SIZE as u64, "partial: {partial}");
    let before = s.requests().len();
    s.set(|c| c.chunk_delay = Duration::ZERO);
    let sink = Arc::new(FileSink::open(&path, p.content_length).unwrap());
    downloader(spec(&p, 4), &saved, sink).run().await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), data());
    let from_zero = s.requests()[before..]
        .iter()
        .filter(|r| r.headers.get("range").is_some_and(|v| v.starts_with("bytes=0-")))
        .count();
    assert_eq!(from_zero, usize::from(saved[0].position == 0));
}

/// A disk that takes long to sync. It keeps the bytes that were there when the last sync began.
#[derive(Default)]
struct SlowSink {
    memory: MemorySink,
    synced: Mutex<Vec<u8>>,
    syncing: AtomicBool,
    written_meanwhile: AtomicUsize,
}

impl Sink for SlowSink {
    fn write_at(&self, position: u64, data: &[u8]) -> std::io::Result<()> {
        if self.syncing.load(Ordering::SeqCst) {
            self.written_meanwhile.fetch_add(1, Ordering::SeqCst);
        }
        self.memory.write_at(position, data)
    }

    fn read_at(&self, position: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.memory.read_at(position, buf)
    }

    fn sync(&self) -> std::io::Result<()> {
        self.syncing.store(true, Ordering::SeqCst);
        let bytes = self.memory.bytes();
        std::thread::sleep(Duration::from_millis(300));
        *self.synced.lock().unwrap() = bytes;
        self.syncing.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn truncate(&self, size: u64) -> std::io::Result<()> {
        self.memory.truncate(size)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_goes_on_beside_writing_and_never_gets_ahead_of_the_disk() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(30),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let expected = data();
    let sink = Arc::new(SlowSink::default());
    let saves = Arc::new(AtomicUsize::new(0));
    let ahead = Arc::new(AtomicUsize::new(0));
    let hooks = || {
        let (sink, saves, ahead, expected) = (
            Arc::clone(&sink),
            Arc::clone(&saves),
            Arc::clone(&ahead),
            expected.clone(),
        );
        Hooks {
            on_checkpoint: Box::new(move |parts| {
                saves.fetch_add(1, Ordering::SeqCst);
                let synced = sink.synced.lock().unwrap();
                for part in parts.iter().filter(|p| p.position > p.start) {
                    let range = usize::try_from(part.start).unwrap()..usize::try_from(part.position).unwrap();
                    if synced.get(range.clone()) != expected.get(range) {
                        ahead.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }),
            ..Hooks::default()
        }
    };
    let options = || DownloaderOptions {
        checkpoint_interval: Duration::from_millis(200),
        ..DownloaderOptions::default()
    };
    let stopped = SegmentedDownloader::new(client(), spec(&p, 4), &[], sink.clone(), options(), hooks());
    let task = tokio::spawn(async move { stopped.run().await });
    until("the first save", || saves.load(Ordering::SeqCst) > 0).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let at_stop = saves.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(
        saves.load(Ordering::SeqCst),
        at_stop,
        "nothing is saved after the download stopped"
    );
    SegmentedDownloader::new(client(), spec(&p, 4), &[], sink.clone(), options(), hooks())
        .run()
        .await
        .unwrap();
    assert_eq!(sink.memory.bytes(), expected);
    assert_eq!(ahead.load(Ordering::SeqCst), 0, "saved bytes that weren't synced");
    assert!(
        sink.written_meanwhile.load(Ordering::SeqCst) > 0,
        "writing waited for the disk"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn waits_as_long_as_the_server_asks_before_trying_again() {
    let s = server(Config::default()).await;
    let p = probe(&s).await;
    s.set(|c| {
        c.status = Some(503);
        c.limit_retry_after_secs = Some(3);
    });
    let sink = Arc::new(MemorySink::default());
    let d = downloader(spec(&p, 1), &[], sink.clone());
    let before = s.requests().len();
    let task = tokio::spawn(async move { d.run().await });
    until("the first request", || s.requests().len() > before).await;
    let asked = Instant::now();
    tokio::time::sleep(Duration::from_millis(500)).await;
    s.set(|c| c.status = None);
    until("the second request", || s.requests().len() > before + 1).await;
    assert!(asked.elapsed() >= Duration::from_secs(2), "{:?}", asked.elapsed());
    task.await.unwrap().unwrap();
    assert_eq!(sink.bytes(), data());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_non_resumable_download_restarts_after_a_drop() {
    let s = server(Config {
        support_range: false,
        cut_after_bytes: Some(100_000),
        cut_responses: 2,
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let sink = Arc::new(MemorySink::default());
    downloader(spec(&p, 8), &[], sink.clone()).run().await.unwrap();
    assert_eq!(sink.bytes(), data());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_non_resumable_download_fails_when_restarting_is_off() {
    let s = server(Config {
        support_range: false,
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    s.set(|c| {
        c.cut_after_bytes = Some(100_000);
        c.cut_responses = 5;
    });
    let options = DownloaderOptions {
        restart_if_not_resumable: false,
        ..DownloaderOptions::default()
    };
    let d = SegmentedDownloader::new(
        client(),
        spec(&p, 8),
        &[],
        Arc::new(MemorySink::default()),
        options,
        Hooks::default(),
    );
    assert!(matches!(d.run().await, Err(DownloadError::ResumeUnsupported(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn detects_a_file_changed_on_the_server() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(40),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let saved: Arc<Mutex<Vec<SegmentState>>> = Arc::default();
    {
        let recorder = Arc::clone(&saved);
        let hooks = Hooks {
            on_checkpoint: Box::new(move |s| *recorder.lock().unwrap() = s.to_vec()),
            ..Hooks::default()
        };
        let options = DownloaderOptions {
            checkpoint_interval: Duration::from_millis(100),
            ..DownloaderOptions::default()
        };
        let d = SegmentedDownloader::new(
            client(),
            spec(&p, 4),
            &[],
            Arc::new(MemorySink::default()),
            options,
            hooks,
        );
        run_until_saved(&d, &saved).await;
    }
    s.set(|c| c.etag = Some("\"v2\"".into()));
    let saved = saved.lock().unwrap().clone();
    let result = downloader(spec(&p, 4), &saved, Arc::new(MemorySink::default()))
        .run()
        .await;
    assert!(matches!(result, Err(DownloadError::FileChanged(_))), "{result:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_a_stream_of_unknown_length() {
    let s = server(Config {
        support_range: false,
        send_length: false,
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let sink = Arc::new(MemorySink::default());
    let d = downloader(spec(&p, 8), &[], sink.clone());
    d.run().await.unwrap();
    assert_eq!(sink.bytes(), data());
    assert_eq!(d.total_bytes(), Some(SIZE as u64));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_throttle_limits_speed() {
    let s = TestServer::start(data()[..300 * 1024].to_vec(), Config::default()).await;
    let p = probe(&s).await;
    let options = DownloaderOptions {
        throttles: vec![Arc::new(Throttle::new(200 * KB))],
        ..DownloaderOptions::default()
    };
    let started = Instant::now();
    SegmentedDownloader::new(
        client(),
        spec(&p, 4),
        &[],
        Arc::new(MemorySink::default()),
        options,
        Hooks::default(),
    )
    .run()
    .await
    .unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "too fast: {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_stops_quickly() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(50),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let d = Arc::new(downloader(spec(&p, 4), &[], Arc::new(MemorySink::default())));
    let running = Arc::clone(&d);
    let task = tokio::spawn(async move { running.run().await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let started = Instant::now();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_connection_count_changes_while_downloading() {
    let whole = sample_data(24 << 20);
    let s = TestServer::start(
        whole.clone(),
        Config {
            chunk_delay: Duration::from_millis(30),
            ..Config::default()
        },
    )
    .await;
    let p = probe(&s).await;
    s.wait_idle().await;
    let sink = Arc::new(MemorySink::default());
    let d = Arc::new(downloader(spec(&p, 2), &[], sink.clone()));
    let running = Arc::clone(&d);
    let task = tokio::spawn(async move { running.run().await });
    until("connections", || d.connection_count() == 2).await;
    for (count, wanted) in [(6, 6), (1, 1), (5, 5), (3, 3), (1, 1), (4, 4)] {
        d.set_connections(count);
        until("connections", || d.connection_count() == wanted).await;
        let before = d.downloaded_bytes();
        until("more data", || d.downloaded_bytes() > before).await;
    }
    assert!(!task.is_finished());
    s.set(|c| c.chunk_delay = Duration::ZERO);
    let parts = task.await.unwrap().unwrap();
    assert!(sink.bytes() == whole);
    assert_eq!(d.downloaded_bytes(), whole.len() as u64, "no byte was counted twice");
    assert!(parts.iter().all(SegmentState::is_done));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_raised_connection_count_keeps_to_the_servers_known_limit() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(20),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    s.wait_idle().await;
    let limited = DownloadSpec {
        max_connections: Some(KnownLimit { most: 2, old: false }),
        ..spec(&p, 1)
    };
    let sink = Arc::new(MemorySink::default());
    let d = Arc::new(downloader(limited, &[], sink.clone()));
    let running = Arc::clone(&d);
    let task = tokio::spawn(async move { running.run().await });
    until("connections", || d.connection_count() == 1).await;
    d.set_connections(8);
    until("connections", || d.connection_count() == 2).await;
    assert_eq!(d.planned_connections(), 2);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(d.connection_count() <= 2);
    task.await.unwrap().unwrap();
    assert_eq!(sink.bytes(), data());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_connection_count_leaves_a_download_that_cant_resume_alone() {
    let s = server(Config {
        support_range: false,
        chunk_delay: Duration::from_millis(5),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let before = s.requests().len();
    let (hooks, events) = recording();
    let sink = Arc::new(MemorySink::default());
    let d = Arc::new(SegmentedDownloader::new(
        client(),
        spec(&p, 4),
        &[],
        sink.clone(),
        DownloaderOptions::default(),
        hooks,
    ));
    let running = Arc::clone(&d);
    let task = tokio::spawn(async move { running.run().await });
    until("connections", || d.connection_count() == 1).await;
    for count in [8, 1, 3] {
        d.set_connections(count);
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    task.await.unwrap().unwrap();
    assert_eq!(sink.bytes(), data());
    assert_eq!(s.requests().len(), before + 1);
    let events = events.lock().unwrap();
    assert!(!events.contains(&EngineEvent::RestartingFromZero), "{events:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn open_connections_stop_when_the_network_is_not_allowed() {
    let s = server(Config {
        chunk_delay: Duration::from_millis(30),
        ..Config::default()
    })
    .await;
    let p = probe(&s).await;
    let (allow, network) = tokio::sync::watch::channel(true);
    let options = DownloaderOptions {
        network: Some(network),
        ..DownloaderOptions::default()
    };
    let sink = Arc::new(MemorySink::default());
    let d = Arc::new(SegmentedDownloader::new(
        client(),
        spec(&p, 4),
        &[],
        sink.clone(),
        options,
        Hooks::default(),
    ));
    let running = Arc::clone(&d);
    let task = tokio::spawn(async move { running.run().await });
    until("the first data", || d.downloaded_bytes() > 0).await;
    allow.send(false).unwrap();
    until("connections", || d.connection_count() == 0).await;
    let stopped_at = d.downloaded_bytes();
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(d.downloaded_bytes(), stopped_at);
    allow.send(true).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(sink.bytes(), data());
}

#[tokio::test(flavor = "multi_thread")]
async fn waits_for_the_network() {
    let s = server(Config::default()).await;
    let p = probe(&s).await;
    let (online, network) = tokio::sync::watch::channel(false);
    let options = DownloaderOptions {
        network: Some(network),
        ..DownloaderOptions::default()
    };
    let sink = Arc::new(MemorySink::default());
    let d = Arc::new(SegmentedDownloader::new(
        client(),
        spec(&p, 4),
        &[],
        sink.clone(),
        options,
        Hooks::default(),
    ));
    let running = Arc::clone(&d);
    let task = tokio::spawn(async move { running.run().await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(d.downloaded_bytes(), 0);
    online.send(true).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(sink.bytes(), data());
}
