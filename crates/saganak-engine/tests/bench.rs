#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Instant;

use saganak_domain::request::RequestOptions;
use saganak_engine::{DownloadSpec, DownloaderOptions, FileSink, Hooks, SegmentedDownloader};
use saganak_net::{ClientConfig, HttpClient, Prober};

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
