#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use saganak_domain::request::RequestOptions;
use saganak_engine::{
    DownloadSpec, DownloaderOptions, EngineEvent, Hooks, MemorySink, RefreshedLink, SAMPLE_LEN, SegmentedDownloader,
    Source, check_same_file, fetch_sample,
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
        check_same_file(&client, &same.url(), &options, total, &sample)
            .await
            .is_ok()
    );
    assert_eq!(
        check_same_file(&client, &other.url(), &options, total, &sample)
            .await
            .unwrap_err(),
        "its bytes differ"
    );
    assert!(
        check_same_file(&client, &shorter.url(), &options, total, &sample)
            .await
            .unwrap_err()
            .contains("size")
    );
}
