use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use saganak_domain::request::RequestOptions;
use saganak_domain::settings::Settings;
use saganak_domain::torrent::{RelPath, TorrentFiles};
use saganak_net::{ClientConfig, HttpClient};
use saganak_testkit::swarm::Swarm;
use saganak_torrent::command::{AddSpec, Command};
use saganak_torrent::config::{NetFacts, config_from};
use saganak_torrent::meta::{Rewrite, rewrite};
use saganak_torrent::relay::{Reach, Relay};
use saganak_torrent::storage::{HandleBudget, Parts, PathBackend, StorageRegistry, TorrentPlacement};
use saganak_torrent::{EngineHandle, LeaseKind};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

async fn raw(addr: &str, request: String) -> String {
    let mut socket = tokio::net::TcpStream::connect(addr).await.expect("connect");
    socket.write_all(request.as_bytes()).await.expect("write");
    let mut out = String::new();
    socket.read_to_string(&mut out).await.expect("read");
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(clippy::too_many_lines)]
async fn trackers_are_reached_through_the_relay() {
    let swarm = Swarm::new(&[("a.bin", 80_000)], 1).await;
    let key = swarm.content.info_hash;
    let client = HttpClient::new(&Relay::client_config(&ClientConfig::default(), &Reach::lan(true))).expect("client");
    let relay = Relay::start(client.clone(), Reach::lan(true)).await.expect("relay");
    let tracker = format!("{}?passkey=x", swarm.tracker.url());
    let (tiers, dropped) = relay.plan_tiers(key, &[vec![tracker, "http://localhost:1/a".into()]], false, &|_| {
        Vec::new()
    });
    assert_eq!(dropped.len(), 0, "the local network is allowed here");
    let route = tiers[0][0].clone();
    assert!(route.starts_with(&format!("http://{}/t/", relay.host())));
    let bytes = rewrite(
        &swarm.content.torrent,
        &Rewrite {
            trackers: &tiers[..1],
            web_seeds: &[],
        },
    )
    .expect("rewritten");

    let data = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    let engine = EngineHandle::spawn(
        config_from(&Settings::default(), &facts, data.path()),
        StorageRegistry::new(HandleBudget::new(8)),
    );
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let wanted: BTreeSet<u32> = [0].into();
    let spec = AddSpec {
        key,
        bytes: Arc::new(bytes),
        placement: TorrentPlacement {
            backend: Arc::new(PathBackend::new(root.path())),
            paths: vec![Some(RelPath::from_parts(&["a.bin"]))],
            wanted: Arc::new(RwLock::new(wanted.clone())),
            files: Arc::new(Mutex::new(TorrentFiles::default())),
            own: BTreeSet::new(),
            parts: Parts::new(root.path().join(".parts")),
            part_ext: false,
            use_existing: false,
            preallocate: false,
        },
        wanted,
        open: None,
        priorities: Vec::new(),
        order: saganak_domain::torrent::PieceOrder::Default,
        paused: false,
        peers: Vec::new(),
        down_bps: None,
        up_bps: None,
        peer_limit: 0,
    };
    engine.call(|r| Command::Add(Box::new(spec), r)).await.expect("added");
    let mut rx = engine.snapshots();
    tokio::time::timeout(
        Duration::from_secs(30),
        rx.wait_for(|s| s.get(&key).is_some_and(|t| t.finished)),
    )
    .await
    .expect("finished through the tracker")
    .expect("alive");
    let ours: Vec<_> = swarm
        .tracker
        .announces()
        .into_iter()
        .filter(|a| a.query.contains("passkey=x"))
        .collect();
    assert!(
        ours.iter()
            .any(|a| a.query.contains("info_hash=") && a.query.contains("&numwant=200")),
        "{ours:?}"
    );
    let session = std::fs::read_to_string(data.path().join("torrent/session/session.json")).unwrap_or_default();
    assert!(!session.contains("passkey"), "librqbit's files never see the passkey");

    relay.mark_completed(key);
    let request = client.get(
        &format!(
            "{route}?info_hash={}&port=1&left=0",
            saganak_torrent::bitv::hex(&key)
                .as_bytes()
                .chunks(2)
                .fold(String::new(), |out, pair| out
                    + "%"
                    + std::str::from_utf8(pair).unwrap_or("00"))
        ),
        &RequestOptions::default(),
        None,
    );
    assert_eq!(client.send(request).await.expect("answered").status().as_u16(), 200);
    relay.announce_stopped(key, Duration::from_secs(1)).await;
    let events: Vec<Option<String>> = swarm
        .tracker
        .announces()
        .into_iter()
        .filter(|a| a.query.contains("passkey=x"))
        .map(|a| a.event)
        .collect();
    assert_eq!(events.iter().filter(|e| e.as_deref() == Some("completed")).count(), 1);
    assert_eq!(events.last().cloned().flatten().as_deref(), Some("stopped"));

    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_trackers_are_left_out() {
    let client = HttpClient::new(&Relay::client_config(&ClientConfig::default(), &Reach::lan(false))).expect("client");
    let relay = Relay::start(client, Reach::lan(false)).await.expect("relay");
    let tiers = vec![vec![
        "http://localhost:1/a".to_owned(),
        "http://127.0.0.1:2/a".to_owned(),
        "udp://t.example:1/a".to_owned(),
    ]];
    let (kept, dropped) = relay.plan_tiers([1; 20], &tiers, false, &|_| vec!["192.168.0.2".parse().expect("ip")]);
    assert_eq!(kept.len(), 0);
    assert_eq!(dropped.len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_local_announces_are_served() {
    let client = HttpClient::new(&Relay::client_config(&ClientConfig::default(), &Reach::lan(true))).expect("client");
    let relay = Relay::start(client, Reach::lan(true)).await.expect("relay");
    let route = relay.route([2; 20], "http://127.0.0.1:1/a");
    let path = route.split_once(&relay.host()).expect("our host").1.to_owned();
    let evil = raw(
        &relay.host(),
        format!("GET {path} HTTP/1.1\r\nHost: evil.example\r\n\r\n"),
    )
    .await;
    assert!(evil.starts_with("HTTP/1.1 421"), "{evil}");
    let browser = raw(
        &relay.host(),
        format!(
            "GET {path} HTTP/1.1\r\nHost: {}\r\nOrigin: https://x\r\n\r\n",
            relay.host()
        ),
    )
    .await;
    assert!(browser.starts_with("HTTP/1.1 403"), "{browser}");
    let random = raw(
        &relay.host(),
        format!("GET /t/{} HTTP/1.1\r\nHost: {}\r\n\r\n", "0".repeat(32), relay.host()),
    )
    .await;
    assert!(random.starts_with("HTTP/1.1 404"), "{random}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trackers_tell_how_many_share() {
    use saganak_testkit::swarm::Tracker;
    use saganak_torrent::scrape::ScrapeRow;
    let tracker = Tracker::start().await;
    let client = HttpClient::new(&Relay::client_config(&ClientConfig::default(), &Reach::lan(true))).expect("client");
    let relay = Relay::start(client, Reach::lan(true)).await.expect("relay");
    let (known, unknown) = ([1; 20], [2; 20]);
    tracker.set_counts(known, 12, 3, 400);
    let odd = "http://127.0.0.1:1/a".to_owned();
    for key in [known, unknown] {
        let _ = relay.plan_tiers(key, &[vec![tracker.url(), odd.clone()]], false, &|_| Vec::new());
    }
    let rows = relay.scrape(&[known, unknown]).await;
    let row = ScrapeRow {
        complete: 12,
        incomplete: 3,
        downloaded: 400,
    };
    assert_eq!(rows, [(known, tracker.url(), row)]);
}
