#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use saganak_domain::download::ResumeSupport;
use saganak_domain::request::RequestOptions;
use saganak_domain::segments::SegmentState;
use saganak_engine::{DownloadSpec, DownloaderOptions, Hooks, MemorySink, SegmentedDownloader};
use saganak_net::{ClientConfig, DownloadError, HttpClient, Prober};
use saganak_testkit::{FtpServer, sample_data};

const SIZE: usize = 2 * 1024 * 1024 + 77;

fn client() -> HttpClient {
    HttpClient::new(&ClientConfig::default()).unwrap()
}

fn run(spec: DownloadSpec, initial: &[SegmentState], sink: Arc<MemorySink>) -> SegmentedDownloader {
    SegmentedDownloader::new(
        client(),
        spec,
        initial,
        sink,
        DownloaderOptions::default(),
        Hooks::default(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_over_ftp_with_several_connections() {
    let data = sample_data(SIZE);
    let server = FtpServer::start("/pub/file.bin", data.clone(), None, Duration::from_millis(1)).await;
    let url = server.url("/pub/file.bin");
    let p = Prober::new(client())
        .probe(&url, &RequestOptions::default())
        .await
        .unwrap();
    assert_eq!(p.content_length, Some(SIZE as u64));
    assert_eq!(p.resume_support, ResumeSupport::Supported);
    assert_eq!(p.file_name, "file.bin");
    assert_eq!(p.last_modified.as_deref(), Some("Thu, 17 Dec 2026 09:30:00 GMT"));
    let sink = Arc::new(MemorySink::default());
    let spec = DownloadSpec {
        connections: 4,
        min_split: 64 * 1024,
        ..DownloadSpec::new(&url, p.content_length, p.resume_support)
    };
    run(spec, &[], sink.clone()).run().await.unwrap();
    assert_eq!(sink.bytes(), data);
    assert!(server.peak_concurrent() >= 2, "parts came over several sessions");
}

#[tokio::test(flavor = "multi_thread")]
async fn continues_an_ftp_download_where_it_stopped() {
    let data = sample_data(SIZE);
    let server = FtpServer::start("/f.bin", data.clone(), None, Duration::ZERO).await;
    let url = server.url("/f.bin");
    let half = (SIZE / 2) as u64;
    let sink = Arc::new(MemorySink::with_bytes(data[..usize::try_from(half).unwrap()].to_vec()));
    let initial = [SegmentState {
        start: 0,
        end: Some(SIZE as u64 - 1),
        position: half,
    }];
    let spec = DownloadSpec {
        connections: 1,
        ..DownloadSpec::new(&url, Some(SIZE as u64), ResumeSupport::Supported)
    };
    run(spec, &initial, sink.clone()).run().await.unwrap();
    assert_eq!(sink.bytes(), data);
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_in_and_reports_a_refused_login() {
    let data = sample_data(1000);
    let server = FtpServer::start("/secret.bin", data.clone(), Some(("ali", "s3cret")), Duration::ZERO).await;
    let prober = Prober::new(client());
    let refused = prober
        .probe(&server.url("/secret.bin"), &RequestOptions::default())
        .await;
    assert!(
        matches!(refused, Err(DownloadError::Http { code: 401, .. })),
        "{refused:?}"
    );
    let options = RequestOptions {
        basic_auth: Some("ali:s3cret".into()),
        ..RequestOptions::default()
    };
    let p = prober.probe(&server.url("/secret.bin"), &options).await.unwrap();
    assert_eq!(p.content_length, Some(1000));
    let with_user = server.url("/secret.bin").replace("ftp://", "ftp://ali:s3cret@");
    let p = prober.probe(&with_user, &RequestOptions::default()).await.unwrap();
    assert_eq!(p.content_length, Some(1000));
    let missing = prober
        .probe(&with_user.replace("secret", "nothing"), &RequestOptions::default())
        .await;
    assert!(
        matches!(missing, Err(DownloadError::Http { code: 404, .. })),
        "{missing:?}"
    );
}
