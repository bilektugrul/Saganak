#![allow(clippy::unwrap_used, clippy::format_push_string)]

use std::sync::Arc;
use std::time::Instant;

use saganak_domain::request::RequestOptions;
use saganak_engine::{DownloadSpec, DownloaderOptions, FileSink, Hooks, SegmentedDownloader};
use saganak_net::{ClientConfig, HttpClient, Prober};

async fn time_download(url: &str, config: ClientConfig, path: &std::path::Path) -> f64 {
    let client = HttpClient::new(&ClientConfig {
        check_certificates: false,
        ..config
    })
    .unwrap();
    let p = Prober::new(client.clone())
        .probe(url, &RequestOptions::default())
        .await
        .unwrap();
    let _ = std::fs::remove_file(path);
    let sink = Arc::new(FileSink::open(path, p.content_length).unwrap());
    let spec = DownloadSpec {
        connections: 8,
        etag: p.etag.clone(),
        ..DownloadSpec::new(&p.final_url, p.content_length, p.resume_support)
    };
    let started = Instant::now();
    SegmentedDownloader::new(client, spec, &[], sink, DownloaderOptions::default(), Hooks::default())
        .run()
        .await
        .unwrap();
    started.elapsed().as_secs_f64()
}

fn median(times: &mut [f64]) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

/// Prints how long a download takes over one HTTP/2 connection, over one with wider windows, and over separate
/// HTTP/1.1 ones, taking turns.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server; measures speed"]
async fn compares_http2_with_separate_connections() {
    let url = std::env::var("SAGANAK_BENCH_URL").unwrap();
    let rounds = std::env::var("SAGANAK_BENCH_ROUNDS").map_or(5, |r| r.parse().unwrap());
    let dir = saganak_tempdir::tempdir().unwrap();
    let path = dir.path().join("bench.part");
    let kinds = [
        ("http2", true, None),
        ("wide", true, Some((4 << 20, 16 << 20))),
        ("http1", false, None),
    ];
    let mut times = vec![Vec::new(); kinds.len()];
    for round in 0..rounds {
        for turn in 0..kinds.len() {
            let kind = (round + turn) % kinds.len();
            let config = ClientConfig {
                http2: kinds[kind].1,
                http2_windows: kinds[kind].2,
                ..ClientConfig::default()
            };
            times[kind].push(time_download(&url, config, &path).await);
        }
    }
    let mut line = String::from("BENCH");
    for ((name, ..), times) in kinds.iter().zip(&mut times) {
        println!("{name} {times:.2?}");
        line += &format!(" {name}={:.2}", median(times));
    }
    println!("{line}");
}

/// `SAGANAK_BENCH_URL=<url> cargo test -p saganak-engine --release --test bench -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a server; measures speed"]
async fn downloads_a_large_file_from_a_local_server() {
    let url = std::env::var("SAGANAK_BENCH_URL").unwrap();
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let p = Prober::new(client.clone())
        .probe(&url, &RequestOptions::default())
        .await
        .unwrap();
    let dir = saganak_tempdir::tempdir().unwrap();
    let path = dir.path().join("bench.part");
    for round in 1..=3 {
        let _ = std::fs::remove_file(&path);
        let sink = Arc::new(FileSink::open(&path, p.content_length).unwrap());
        let spec = DownloadSpec {
            connections: 8,
            ..DownloadSpec::new(&p.final_url, p.content_length, p.resume_support)
        };
        let started = Instant::now();
        SegmentedDownloader::new(
            client.clone(),
            spec,
            &[],
            sink,
            DownloaderOptions::default(),
            Hooks::default(),
        )
        .run()
        .await
        .unwrap();
        let secs = started.elapsed().as_secs_f64();
        #[allow(clippy::cast_precision_loss)]
        let mb = p.content_length.unwrap() as f64 / 1_048_576.0;
        println!("rust round {round}: {secs:.2} s, {:.0} MB/s", mb / secs);
    }
}
