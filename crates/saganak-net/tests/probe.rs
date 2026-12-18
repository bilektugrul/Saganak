#![allow(clippy::unwrap_used)]

use saganak_domain::agents::{NEUTRAL_USER_AGENT, WINDOWS_USER_AGENT};
use saganak_domain::download::ResumeSupport;
use saganak_domain::request::RequestOptions;
use saganak_domain::settings::{DnsProtocol, Settings};
use saganak_net::{ClientConfig, DownloadError, HttpClient, Prober};
use saganak_testkit::{Config, TestServer, sample_data};

const SIZE: usize = 3 * 1024 * 1024 + 123;

fn prober() -> Prober {
    Prober::new(HttpClient::new(&ClientConfig::default()).unwrap())
}

async fn server(config: Config) -> TestServer {
    TestServer::start(sample_data(SIZE), config).await
}

fn options() -> RequestOptions {
    RequestOptions::default()
}

#[tokio::test]
async fn detects_resumable_files_and_their_names() {
    let s = server(Config {
        content_disposition: Some("attachment; filename*=UTF-8''Caf%C3%A9%20file.bin".into()),
        ..Config::default()
    })
    .await;
    let p = prober().probe(&s.url(), &options()).await.unwrap();
    assert_eq!(p.resume_support, ResumeSupport::Supported);
    assert_eq!(p.content_length, Some(SIZE as u64));
    assert_eq!(p.file_name, "Café file.bin");
    assert!(p.supports_segmentation());
}

#[tokio::test]
async fn falls_back_to_a_neutral_identity_when_the_browser_one_is_dropped() {
    let s = server(Config {
        drop_browser_agents: true,
        ..Config::default()
    })
    .await;
    let browser = RequestOptions {
        user_agent: Some(WINDOWS_USER_AGENT.into()),
        ..options()
    };
    let p = prober().probe(&s.url(), &browser).await.unwrap();
    assert_eq!(p.user_agent.as_deref(), Some(NEUTRAL_USER_AGENT));
    assert_eq!(p.content_length, Some(SIZE as u64));
    let normal = server(Config::default()).await;
    assert_eq!(prober().probe(&normal.url(), &browser).await.unwrap().user_agent, None);
}

#[tokio::test]
async fn drops_a_referer_the_server_refuses() {
    let s = server(Config {
        refuse_referer: true,
        ..Config::default()
    })
    .await;
    let with_referer = RequestOptions {
        referer: Some("https://other.example/".into()),
        ..options()
    };
    let p = prober().probe(&s.url(), &with_referer).await.unwrap();
    assert!(p.dropped_referer);
    assert_eq!(p.content_length, Some(SIZE as u64));
    let normal = server(Config::default()).await;
    assert!(
        !prober()
            .probe(&normal.url(), &with_referer)
            .await
            .unwrap()
            .dropped_referer
    );
}

#[tokio::test]
async fn sends_the_site_as_referer_when_the_server_wants_one() {
    let s = server(Config {
        need_referer: true,
        ..Config::default()
    })
    .await;
    let p = prober().probe(&s.url(), &options()).await.unwrap();
    let site = format!("{}/", s.url().split('/').take(3).collect::<Vec<_>>().join("/"));
    assert_eq!(p.added_referer.as_deref(), Some(site.as_str()));
    assert_eq!(p.content_length, Some(SIZE as u64));
    let normal = server(Config::default()).await;
    assert_eq!(
        prober().probe(&normal.url(), &options()).await.unwrap().added_referer,
        None
    );
}

#[tokio::test]
async fn connects_like_a_browser_when_turned_away() {
    let s = server(Config {
        need_browser: true,
        ..Config::default()
    })
    .await;
    let p = prober().probe(&s.url(), &options()).await.unwrap();
    assert!(p.browser_tls);
    assert_eq!(p.content_length, Some(SIZE as u64));
    assert!(
        !prober()
            .probe(&server(Config::default()).await.url(), &options())
            .await
            .unwrap()
            .browser_tls
    );
}

#[tokio::test]
async fn detects_files_served_only_in_bounded_ranges() {
    let s = server(Config {
        bounded_only: Some(256 * 1024),
        content_disposition: Some("attachment; filename=\"rom.zip\"".into()),
        ..Config::default()
    })
    .await;
    let p = prober().probe(&s.url(), &options()).await.unwrap();
    assert!(p.bounded_ranges);
    assert_eq!(p.content_length, Some(SIZE as u64));
    assert_eq!(p.file_name, "rom.zip");
    let normal = server(Config::default()).await;
    assert!(!prober().probe(&normal.url(), &options()).await.unwrap().bounded_ranges);
}

#[tokio::test]
async fn detects_non_resumable_files() {
    let s = server(Config {
        support_range: false,
        ..Config::default()
    })
    .await;
    let p = prober().probe(&s.url(), &options()).await.unwrap();
    assert_eq!(p.resume_support, ResumeSupport::NotSupported);
    assert_eq!(p.content_length, Some(SIZE as u64));
    assert_eq!(p.file_name, "test file.bin");
}

#[tokio::test]
async fn verifies_ranges_despite_accept_ranges_none() {
    let s = server(Config {
        misreport_ranges: true,
        ..Config::default()
    })
    .await;
    let p = prober().probe(&s.url(), &options()).await.unwrap();
    assert_eq!(p.resume_support, ResumeSupport::Supported);
    assert_eq!(p.content_length, Some(SIZE as u64));
}

#[tokio::test]
async fn reports_http_errors() {
    let s = server(Config {
        status: Some(404),
        ..Config::default()
    })
    .await;
    let error = prober().probe(&s.url(), &options()).await.unwrap_err();
    assert!(matches!(error, DownloadError::Http { code: 404, .. }));
    assert!(error.is_link_expired());
}

#[tokio::test]
async fn reports_a_cloudflare_check_and_passes_with_the_clearance_cookie() {
    let s = server(Config {
        clearance_cookie: Some("cf_clearance=ok".into()),
        ..Config::default()
    })
    .await;
    let error = prober().probe(&s.url(), &options()).await.unwrap_err();
    assert!(matches!(error, DownloadError::Challenge { code: 403, .. }), "{error:?}");
    let cookies = RequestOptions {
        cookies: Some("a=1; cf_clearance=ok".into()),
        ..options()
    };
    assert_eq!(
        prober().probe(&s.url(), &cookies).await.unwrap().content_length,
        Some(SIZE as u64)
    );
}

#[tokio::test]
async fn unknown_length() {
    let s = server(Config {
        support_range: false,
        send_length: false,
        ..Config::default()
    })
    .await;
    let p = prober().probe(&s.url(), &options()).await.unwrap();
    assert_eq!(p.content_length, None);
    assert!(!p.supports_segmentation());
}

#[tokio::test]
#[ignore = "needs the internet"]
async fn finds_hosts_through_the_chosen_resolver() {
    for protocol in [DnsProtocol::Https, DnsProtocol::Tls, DnsProtocol::Plain] {
        let settings = Settings {
            dns_protocol: protocol,
            ..Settings::default()
        };
        let ips = saganak_net::FallbackResolver::with_config(saganak_net::DnsConfig::from_settings(&settings))
            .from_upstream("example.com")
            .await
            .unwrap_or_else(|| panic!("{protocol:?}"));
        assert_ne!(ips, Vec::<std::net::IpAddr>::new());
    }
}

#[tokio::test]
#[ignore = "needs the internet"]
async fn browser_handshake_looks_like_chrome() {
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let options = RequestOptions {
        user_agent: Some(WINDOWS_USER_AGENT.to_owned()),
        browser_tls: true,
        ..RequestOptions::default()
    };
    let reply = client
        .send(client.get("https://tls.peet.ws/api/clean", &options, None))
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let reply = String::from_utf8(reply).unwrap();
    println!("{reply}");
    assert!(reply.contains("t13d1516h2_8daaf6152771"), "{reply}");
}
