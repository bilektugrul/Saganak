#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use saganak_domain::request::RequestOptions;
use saganak_engine::{
    DownloadSpec, DownloaderOptions, EngineEvent, Hooks, KnownLimit, MemorySink, RefreshedLink, SAMPLE_LEN,
    SegmentedDownloader, Source, check_same_file, fetch_sample, options_for,
};
use saganak_net::{ClientConfig, HttpClient, Prober};
use saganak_testkit::{Config, TestServer, sample_data};

const SIZE: usize = 3 * 1024 * 1024 + 77;

fn client() -> HttpClient {
    HttpClient::new(&ClientConfig {
        read_timeout: Duration::from_secs(10),
        ..ClientConfig::default()
    })
    .unwrap()
}

fn slow() -> Config {
    Config {
        chunk_delay: Duration::from_millis(1),
        ..Config::default()
    }
}

fn mirror(server: &TestServer) -> Source {
    Source {
        url: server.url(),
        options: RequestOptions::default(),
        validator: None,
        max_connections: None,
        served_from: None,
        bounded: false,
    }
}

async fn spec(server: &TestServer, mirrors: Vec<Source>) -> DownloadSpec {
    let p = Prober::new(client())
        .probe(&server.url(), &RequestOptions::default())
        .await
        .unwrap();
    DownloadSpec {
        connections: 6,
        min_split: 64 * 1024,
        max_retries: 5,
        mirrors,
        ..DownloadSpec::new(&p.final_url, p.content_length, p.resume_support)
    }
}

type Events = Arc<Mutex<Vec<EngineEvent>>>;

fn run(spec: DownloadSpec, options: DownloaderOptions) -> (SegmentedDownloader, Arc<MemorySink>, Events) {
    let events: Events = Arc::default();
    let log = Arc::clone(&events);
    let hooks = Hooks {
        on_event: Box::new(move |e| log.lock().unwrap().push(e.clone())),
        ..Hooks::default()
    };
    let sink = Arc::new(MemorySink::default());
    (
        SegmentedDownloader::new(client(), spec, &[], sink.clone(), options, hooks),
        sink,
        events,
    )
}

async fn until(ready: impl Fn() -> bool) {
    let wait = async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn mirrors_share_the_download() {
    let (a, b) = (
        TestServer::start(sample_data(SIZE), slow()).await,
        TestServer::start(sample_data(SIZE), slow()).await,
    );
    let (downloader, sink, _) = run(spec(&a, vec![mirror(&b)]).await, DownloaderOptions::default());
    downloader.run().await.unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert!(b.range_requests() > 0, "the mirror served parts");
    let sources = downloader.sources();
    assert_eq!(sources.len(), 2);
    assert!(sources.iter().all(|s| s.delivered > 0 && !s.dropped), "{sources:?}");
    assert_eq!(sources.iter().map(|s| s.delivered).sum::<u64>(), SIZE as u64);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_mirror_is_dropped_and_the_rest_carry_on() {
    let a = TestServer::start(sample_data(SIZE), slow()).await;
    let broken = TestServer::start(
        sample_data(SIZE),
        Config {
            status: Some(404),
            ..Config::default()
        },
    )
    .await;
    let (downloader, sink, events) = run(spec(&a, vec![mirror(&broken)]).await, DownloaderOptions::default());
    downloader.run().await.unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert!(downloader.sources()[1].dropped);
    let events = events.lock().unwrap();
    assert!(
        events.iter().any(|e| matches!(e, EngineEvent::SourceDropped { .. })),
        "{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_link_is_refreshed() {
    let expired = TestServer::start(
        sample_data(SIZE),
        Config {
            status: Some(410),
            ..Config::default()
        },
    )
    .await;
    let fresh = TestServer::start(sample_data(SIZE), slow()).await;
    let mut spec = spec(&fresh, Vec::new()).await;
    spec.url = expired.url();
    let calls = Arc::new(Mutex::new(0));
    let (url, counter) = (fresh.url(), Arc::clone(&calls));
    let options = DownloaderOptions {
        refresher: Some(Arc::new(move || {
            *counter.lock().unwrap() += 1;
            let url = url.clone();
            Box::pin(async move { Some(RefreshedLink { url, options: None }) })
        })),
        ..DownloaderOptions::default()
    };
    let (downloader, sink, events) = run(spec, options);
    downloader.run().await.unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert_eq!(*calls.lock().unwrap(), 1, "one refresh for every connection");
    let events = events.lock().unwrap();
    assert!(
        events.iter().any(|e| matches!(e, EngineEvent::LinkRefreshed { .. })),
        "{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_link_without_a_refresher_fails() {
    let expired = TestServer::start(
        sample_data(SIZE),
        Config {
            status: Some(410),
            ..Config::default()
        },
    )
    .await;
    let fresh = TestServer::start(sample_data(SIZE), Config::default()).await;
    let mut spec = spec(&fresh, Vec::new()).await;
    spec.url = expired.url();
    let (downloader, _, _) = run(spec, DownloaderOptions::default());
    let error = downloader.run().await.unwrap_err();
    assert_eq!(error.http_code(), 410);
}

#[tokio::test]
async fn only_the_same_file_counts_as_a_mirror() {
    let client = client();
    let a = TestServer::start(sample_data(SIZE), Config::default()).await;
    let same = TestServer::start(sample_data(SIZE), Config::default()).await;
    let mut other = sample_data(SIZE);
    other[SIZE / 2] ^= 0xff;
    let other = TestServer::start(other, Config::default()).await;
    let shorter = TestServer::start(sample_data(SIZE - 1), Config::default()).await;
    let options = RequestOptions::default();
    let sample = fetch_sample(&client, &a.url(), &options, SIZE as u64 / 2 - 10, SAMPLE_LEN)
        .await
        .unwrap();
    assert_eq!(sample.bytes.len() as u64, SAMPLE_LEN);
    let total = SIZE as u64;
    assert!(
        check_same_file(
            &client,
            &a.url(),
            &same.url(),
            &options,
            total,
            std::slice::from_ref(&sample)
        )
        .await
        .is_ok()
    );
    assert_eq!(
        check_same_file(
            &client,
            &a.url(),
            &other.url(),
            &options,
            total,
            std::slice::from_ref(&sample)
        )
        .await
        .unwrap_err(),
        "its bytes differ"
    );
    assert!(
        check_same_file(
            &client,
            &a.url(),
            &shorter.url(),
            &options,
            total,
            std::slice::from_ref(&sample)
        )
        .await
        .unwrap_err()
        .contains("size")
    );
}

fn limits(events: &Events) -> Vec<(String, usize)> {
    events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ServerLimit { host, limit } => Some((host.clone(), *limit)),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limited_mirror_does_not_shrink_the_others() {
    let a = TestServer::start(sample_data(SIZE), slow()).await;
    let limited = TestServer::start(
        sample_data(SIZE),
        Config {
            max_concurrent: Some(1),
            ..slow()
        },
    )
    .await;
    let (downloader, sink, events) = run(spec(&a, vec![mirror(&limited)]).await, DownloaderOptions::default());
    downloader.run().await.unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert!(limited.refused() > 0);
    let sources = downloader.sources();
    assert!(!sources[1].dropped, "a limit isn't a fault: {sources:?}");
    assert_eq!((sources[0].limit, sources[1].limit), (None, Some(1)));
    assert_eq!(
        downloader.server_connection_limit(),
        0,
        "the link's server refused nothing"
    );
    assert_eq!(limits(&events).len(), 1);
    assert!(a.peak_concurrent() >= 4, "{}", a.peak_concurrent());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mirror_that_starts_refusing_is_set_aside() {
    let a = TestServer::start(sample_data(SIZE), slow()).await;
    let refusing = TestServer::start(
        sample_data(SIZE),
        Config {
            status: Some(403),
            ..Config::default()
        },
    )
    .await;
    let (downloader, sink, events) = run(spec(&a, vec![mirror(&refusing)]).await, DownloaderOptions::default());
    tokio::time::timeout(Duration::from_secs(20), downloader.run())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert_eq!(downloader.sources()[1].delivered, 0);
    assert!(refusing.requests().len() < 15, "{}", refusing.requests().len());
    assert_eq!(limits(&events), Vec::new());
    assert!(a.peak_concurrent() >= 4, "{}", a.peak_concurrent());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_slowing_ranges_leaves_them_to_the_mirror() {
    let slowing = TestServer::start(
        sample_data(SIZE),
        Config {
            chunk_delay: Duration::from_millis(20),
            ranged_chunk_delay: Duration::from_millis(300),
            ..Config::default()
        },
    )
    .await;
    let quick = TestServer::start(
        sample_data(SIZE),
        Config {
            chunk_delay: Duration::from_millis(40),
            ..Config::default()
        },
    )
    .await;
    let (downloader, sink, _) = run(spec(&slowing, vec![mirror(&quick)]).await, DownloaderOptions::default());
    tokio::time::timeout(Duration::from_secs(30), downloader.run())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    let sources = downloader.sources();
    assert!(sources[1].delivered > SIZE as u64 / 4, "{sources:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_mirror_does_not_hold_up_the_end() {
    let quick = TestServer::start(sample_data(SIZE), slow()).await;
    let crawling = TestServer::start(
        sample_data(SIZE),
        Config {
            chunk_delay: Duration::from_millis(400),
            ..Config::default()
        },
    )
    .await;
    let (downloader, sink, _) = run(
        spec(&quick, vec![mirror(&crawling)]).await,
        DownloaderOptions::default(),
    );
    let started = std::time::Instant::now();
    downloader.run().await.unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert!(started.elapsed() < Duration::from_secs(6), "{:?}", started.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_joins_and_leaves_a_running_download() {
    let slow_link = TestServer::start(
        sample_data(SIZE),
        Config {
            chunk_delay: Duration::from_millis(40),
            max_concurrent: Some(2),
            ..Config::default()
        },
    )
    .await;
    let b = TestServer::start(
        sample_data(SIZE),
        Config {
            chunk_delay: Duration::from_millis(20),
            ..Config::default()
        },
    )
    .await;
    let mut spec = spec(&slow_link, Vec::new()).await;
    spec.max_connections = Some(KnownLimit { most: 2, old: false });
    slow_link.wait_idle().await;
    let (downloader, sink, _) = run(spec, DownloaderOptions::default());
    let downloader = Arc::new(downloader);
    let running = tokio::spawn({
        let d = Arc::clone(&downloader);
        async move { d.run().await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    downloader.add_source(mirror(&b));
    until(|| downloader.sources()[1].delivered > 0).await;
    downloader.remove_source(&b.url());
    tokio::time::sleep(Duration::from_millis(100)).await;
    let left = b.range_requests();
    running.await.unwrap().unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert!(downloader.sources()[1].removed);
    assert_eq!(b.range_requests(), left, "a removed source isn't asked again");
}

#[test]
fn credentials_stay_on_the_links_server() {
    let options = RequestOptions {
        user_agent: Some("agent".into()),
        referer: Some("https://a.example.com/page".into()),
        cookies: Some("session=1".into()),
        basic_auth: Some("user:secret".into()),
        headers: [("Authorization".to_owned(), "Bearer x".to_owned())].into(),
        browser_tls: false,
    };
    let link = "https://a.example.com/f.bin";
    assert_eq!(
        options_for(link, &options, "https://a.example.com/other/f.bin"),
        options
    );
    for other in [
        "https://b.example.com/f.bin",
        "http://a.example.com/f.bin",
        "https://a.example.com:8443/f.bin",
        "https://mirror.org/f.bin",
    ] {
        let seen = options_for(link, &options, other);
        assert_eq!(seen.user_agent.as_deref(), Some("agent"));
        assert!(
            seen.cookies.is_none() && seen.basic_auth.is_none() && seen.headers.is_empty() && seen.referer.is_none(),
            "{other}"
        );
    }
}

#[tokio::test]
async fn a_mirror_keeps_what_its_check_corrected() {
    let client = client();
    let a = TestServer::start(sample_data(SIZE), Config::default()).await;
    let picky = TestServer::start(
        sample_data(SIZE),
        Config {
            need_referer: true,
            ..Config::default()
        },
    )
    .await;
    let options = RequestOptions::default();
    let sample = fetch_sample(&client, &a.url(), &options, 0, SAMPLE_LEN).await.unwrap();
    let source = check_same_file(&client, &a.url(), &picky.url(), &options, SIZE as u64, &[sample])
        .await
        .unwrap();
    assert!(source.options.referer.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_plain_stream_goes_on_with_few_requests() {
    let s = TestServer::start(
        sample_data(SIZE),
        Config {
            chunk_delay: Duration::from_millis(20),
            ranged_chunk_delay: Duration::from_millis(250),
            cut_after_bytes: Some(1_500_000),
            cut_responses: 1,
            ..Config::default()
        },
    )
    .await;
    let mut spec = spec(&s, Vec::new()).await;
    s.wait_idle().await;
    spec.connections = 3;
    s.set(|c| c.cut_responses = 2);
    let (downloader, sink, _) = run(spec, DownloaderOptions::default());
    let running = downloader.run();
    tokio::time::timeout(Duration::from_secs(40), running)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert!(s.requests().len() < 20, "{}", s.requests().len());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_source_is_used_before_the_running_parts_end() {
    let config = Config {
        chunk_delay: Duration::from_millis(250),
        ..Config::default()
    };
    let a = TestServer::start(sample_data(SIZE), config.clone()).await;
    let b = TestServer::start(sample_data(SIZE), config).await;
    let (downloader, sink, _) = run(spec(&a, Vec::new()).await, DownloaderOptions::default());
    let downloader = Arc::new(downloader);
    let running = tokio::spawn({
        let d = Arc::clone(&downloader);
        async move { d.run().await }
    });
    tokio::time::sleep(Duration::from_millis(400)).await;
    downloader.add_source(mirror(&b));
    until(|| downloader.sources().iter().all(|s| s.receiving == 3)).await;
    for server in [&a, &b] {
        server.set(|c| c.chunk_delay = Duration::ZERO);
    }
    running.await.unwrap().unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mirror_sending_the_whole_file_never_starts_it_over() {
    let link = TestServer::start(
        sample_data(SIZE),
        Config {
            cut_after_bytes: Some(1_000_000),
            cut_responses: 2,
            ..slow()
        },
    )
    .await;
    let changed = TestServer::start(
        vec![7; SIZE],
        Config {
            support_range: false,
            ..slow()
        },
    )
    .await;
    let mut spec = spec(&link, vec![mirror(&changed)]).await;
    spec.connections = 1;
    let (downloader, sink, _) = run(spec, DownloaderOptions::default());
    downloader.run().await.unwrap();
    assert!(!changed.requests().is_empty(), "the mirror was asked");
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert_eq!(downloader.sources()[1].delivered, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_ends_when_every_address_fails() {
    let failing = Config {
        status: Some(503),
        ..Config::default()
    };
    let link = TestServer::start(sample_data(SIZE), Config::default()).await;
    let other = TestServer::start(sample_data(SIZE), failing).await;
    let mut spec = spec(&link, vec![mirror(&other)]).await;
    spec.max_retries = 1;
    link.set(|c| c.status = Some(503));
    let (downloader, _, _) = run(spec, DownloaderOptions::default());
    let ended = tokio::time::timeout(Duration::from_secs(60), downloader.run())
        .await
        .unwrap();
    assert_eq!(ended.unwrap_err().http_code(), 503);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusing_address_on_the_links_server_is_set_aside() {
    let server = TestServer::start(
        sample_data(SIZE),
        Config {
            refuse_path: Some("refused".into()),
            chunk_delay: Duration::from_millis(20),
            ..Config::default()
        },
    )
    .await;
    let refused = Source {
        url: format!("{}?refused", server.url()),
        ..mirror(&server)
    };
    let (downloader, sink, events) = run(spec(&server, vec![refused]).await, DownloaderOptions::default());
    downloader.run().await.unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert_eq!(limits(&events), Vec::new(), "the server itself isn't limited");
    assert!(server.refused() < 15, "{}", server.refused());
    assert!(server.peak_concurrent() >= 4, "{}", server.peak_concurrent());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mirror_added_after_ranges_turned_out_slow_is_used() {
    let slowing = TestServer::start(
        sample_data(SIZE * 2),
        Config {
            chunk_delay: Duration::from_millis(30),
            ranged_chunk_delay: Duration::from_millis(600),
            ..Config::default()
        },
    )
    .await;
    let quick = TestServer::start(sample_data(SIZE * 2), slow()).await;
    let (downloader, sink, _) = run(spec(&slowing, Vec::new()).await, DownloaderOptions::default());
    let downloader = Arc::new(downloader);
    let running = tokio::spawn({
        let d = Arc::clone(&downloader);
        async move { d.run().await }
    });
    until(|| downloader.range_throttled()).await;
    downloader.add_source(mirror(&quick));
    running.await.unwrap().unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE * 2));
    assert!(downloader.sources()[1].delivered > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_mirror_costs_little_time() {
    let size = 24 << 20;
    let link = TestServer::start(
        sample_data(size),
        Config {
            chunk_delay: Duration::from_millis(15),
            ..Config::default()
        },
    )
    .await;
    let crawling = TestServer::start(
        sample_data(size),
        Config {
            chunk_delay: Duration::from_millis(300),
            ..Config::default()
        },
    )
    .await;
    let mut times = Vec::new();
    for mirrors in [Vec::new(), vec![mirror(&crawling)]] {
        let (downloader, sink, _) = run(spec(&link, mirrors).await, DownloaderOptions::default());
        let started = std::time::Instant::now();
        downloader.run().await.unwrap();
        times.push(started.elapsed());
        assert!(sink.bytes() == sample_data(size));
    }
    assert!(times[1] < times[0].mul_f32(1.4) + Duration::from_secs(1), "{times:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mirror_capping_its_replies_is_not_at_fault() {
    let link = TestServer::start(sample_data(SIZE), slow()).await;
    let capping = TestServer::start(
        sample_data(SIZE),
        Config {
            max_reply: Some(100_000),
            ..slow()
        },
    )
    .await;
    let (downloader, sink, events) = run(spec(&link, vec![mirror(&capping)]).await, DownloaderOptions::default());
    downloader.run().await.unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    assert!(downloader.sources()[1].delivered > 0);
    let events = events.lock().unwrap();
    let faults = events
        .iter()
        .filter(|e| matches!(e, EngineEvent::SegmentRetry { .. } | EngineEvent::SourceDropped { .. }));
    assert_eq!(faults.count(), 0, "{events:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_redirecting_links_limit_belongs_to_the_server_that_answers() {
    let target = TestServer::start(
        sample_data(SIZE),
        Config {
            max_concurrent: Some(2),
            ..slow()
        },
    )
    .await;
    let link = TestServer::start(
        Vec::new(),
        Config {
            redirect: Some(target.url()),
            ..Config::default()
        },
    )
    .await;
    let mut spec = spec(&target, Vec::new()).await;
    spec.url = link.url().replace("127.0.0.1", "localhost");
    spec.served_from = Some(target.url());
    let (downloader, sink, events) = run(spec, DownloaderOptions::default());
    downloader.run().await.unwrap();
    assert_eq!(sink.bytes(), sample_data(SIZE));
    let seen = limits(&events);
    assert_ne!(seen, Vec::new());
    assert!(seen.iter().all(|(host, _)| host == "127.0.0.1"), "{seen:?}");
}

#[tokio::test]
async fn a_redirecting_mirror_keeps_its_own_address() {
    let client = client();
    let target = TestServer::start(sample_data(SIZE), Config::default()).await;
    let redirecting = TestServer::start(
        Vec::new(),
        Config {
            redirect: Some(target.url()),
            ..Config::default()
        },
    )
    .await;
    let options = RequestOptions::default();
    let sample = fetch_sample(&client, &target.url(), &options, 0, SAMPLE_LEN)
        .await
        .unwrap();
    let source = check_same_file(
        &client,
        &target.url(),
        &redirecting.url(),
        &options,
        SIZE as u64,
        &[sample],
    )
    .await
    .unwrap();
    assert_eq!(source.url, redirecting.url(), "where it leads may expire");
    assert_eq!(source.served(), target.url());
}
