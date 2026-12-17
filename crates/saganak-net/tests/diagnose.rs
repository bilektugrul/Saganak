#![allow(clippy::unwrap_used)]

use saganak_domain::request::RequestOptions;
use saganak_net::diagnose::{Advice, StepKind, diagnose};
use saganak_net::{ClientConfig, FallbackResolver, HttpClient};
use saganak_testkit::{Config, TestServer, sample_data};

#[tokio::test]
async fn a_working_server_passes_every_step() {
    let s = TestServer::start(sample_data(1000), Config::default()).await;
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let d = diagnose(
        &client,
        &FallbackResolver::new(),
        &s.url(),
        &RequestOptions::default(),
        false,
    )
    .await;
    let kinds: Vec<StepKind> = d.steps.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, [StepKind::Name, StepKind::Connect, StepKind::Request]);
    assert!(d.steps.iter().all(|s| s.ok), "{d:?}");
    assert_eq!(d.advice, Advice::Fine);
}

#[tokio::test]
async fn a_closed_port_is_unreachable() {
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let d = diagnose(
        &client,
        &FallbackResolver::new(),
        &format!("http://127.0.0.1:{port}/a.bin"),
        &RequestOptions::default(),
        false,
    )
    .await;
    assert_eq!(d.advice, Advice::Unreachable, "{d:?}");
    assert!(d.steps.iter().any(|s| s.kind == StepKind::Connect && !s.ok));
}
