#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use saganak_domain::request::RequestOptions;
use saganak_engine::{DownloadSpec, DownloaderOptions, Hooks, MemorySink, SegmentedDownloader};
use saganak_net::{ClientConfig, HttpClient, Prober};
use saganak_testkit::{Config, Fault, TestServer, sample_data};

const SIZE: usize = 64 << 20;
const ROUNDS: usize = 10;
/// How long each reply waits per 16 KB, in turn: connections of very different speeds, the same in every round.
const DELAYS_MS: [u64; 11] = [4, 9, 2, 12, 3, 6, 2, 8, 5, 3, 10];

struct Took {
    seconds: f64,
    requests: usize,
    refused: usize,
}

async fn download(data: &[u8], accept_delay: Duration, max_concurrent: Option<usize>, tail: bool) -> Took {
    let faults = (0..1000)
        .map(|n| {
            let delay = Duration::from_millis(DELAYS_MS[n % DELAYS_MS.len()]);
            (n, Fault::SlowAfter(0, delay))
        })
        .collect();
    let config = Config {
        accept_delay,
        max_concurrent,
        faults,
        ..Config::default()
    };
    let server = TestServer::start(data.to_vec(), config).await;
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let p = Prober::new(client.clone())
        .probe(&server.url(), &RequestOptions::default())
        .await
        .unwrap();
    server.wait_idle().await;
    server.restart_replies();
    let before = server.requests().len();
    let mut spec = DownloadSpec {
        connections: 8,
        etag: p.etag.clone(),
        ..DownloadSpec::new(&p.final_url, p.content_length, p.resume_support)
    };
    let mut options = DownloaderOptions::default();
    if tail {
        spec.min_split = 256 * 1024;
        options.split_seconds = 1;
    }
    let sink = Arc::new(MemorySink::with_bytes(vec![0; data.len()]));
    let downloader = SegmentedDownloader::new(client, spec, &[], sink.clone(), options, Hooks::default());
    let started = Instant::now();
    downloader.run().await.unwrap();
    let seconds = started.elapsed().as_secs_f64();
    assert!(sink.bytes() == data);
    Took {
        seconds,
        requests: server.requests().len() - before,
        refused: server.refused(),
    }
}

fn median(took: &[Took], figure: impl Fn(&Took) -> f64) -> f64 {
    let mut figures: Vec<f64> = took.iter().map(figure).collect();
    figures.sort_by(f64::total_cmp);
    f64::midpoint(figures[(figures.len() - 1) / 2], figures[figures.len() / 2])
}

/// Prints how long downloads take when parts are split as usual and when they are split closer to their end.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measures speed"]
#[allow(clippy::cast_precision_loss)]
async fn compares_splitting_closer_to_the_end() {
    let data = sample_data(SIZE);
    for (delay, most) in [(20, None), (60, None), (450, None), (60, Some(2))] {
        let mut took = [Vec::new(), Vec::new()];
        for round in 0..ROUNDS {
            for tail in [round % 2 == 0, round % 2 != 0] {
                let one = download(&data, Duration::from_millis(delay), most, tail).await;
                took[usize::from(tail)].push(one);
            }
        }
        for (name, took) in ["usual", "tail"].iter().zip(&took) {
            println!(
                "BENCH open={delay}ms limit={most:?} {name}: {:.2} s, {} requests, {} refused",
                median(took, |t| t.seconds),
                median(took, |t| t.requests as f64),
                median(took, |t| t.refused as f64),
            );
        }
    }
}
