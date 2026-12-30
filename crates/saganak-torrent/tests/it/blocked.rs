use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use saganak_domain::request::RequestOptions;
use saganak_domain::settings::Settings;
use saganak_domain::torrent::{RelPath, TorrentFiles};
use saganak_net::{ClientConfig, HttpClient};
use saganak_testkit::FileServer;
use saganak_testkit::swarm::{Swarm, redirecting_tracker};
use saganak_torrent::command::{AddSpec, Command};
use saganak_torrent::config::{EngineConfig, NetFacts, config_from};
use saganak_torrent::relay::{Reach, Relay};
use saganak_torrent::storage::{HandleBudget, Parts, PathBackend, StorageRegistry, TorrentPlacement};
use saganak_torrent::{EngineHandle, LeaseKind};

/// Whether the torrent finishes when the seeder is known as `::ffff:127.0.0.1`.
async fn finishes_from_mapped_peer(block_local: bool) -> bool {
    let swarm = Swarm::new(&[("a.bin", 60_000)], 1).await;
    let seeder = swarm.seeders[0].addr;
    let mapped = SocketAddr::from((Ipv4Addr::LOCALHOST.to_ipv6_mapped(), seeder.port()));
    let key = swarm.content.info_hash;
    let data = saganak_tempdir::tempdir().expect("ok");
    let root = saganak_tempdir::tempdir().expect("ok");
    let facts = NetFacts {
        test: true,
        ..NetFacts::default()
    };
    let config = EngineConfig {
        block_local,
        ipv4_only: false,
        ..config_from(&Settings::default(), &facts, data.path())
    };
    let engine = EngineHandle::spawn(config, StorageRegistry::new(HandleBudget::new(8)));
    let _lease = engine.lease(LeaseKind::Lookup(1));
    let wanted: BTreeSet<u32> = [0].into();
    let spec = AddSpec {
        key,
        bytes: Arc::new(swarm.content.torrent.clone()),
        placement: TorrentPlacement {
            backend: Arc::new(PathBackend::new(root.path())),
            paths: vec![Some(RelPath::from_parts(&["a.bin"]))],
            wanted: Arc::new(RwLock::new(wanted.clone())),
            files: Arc::new(Mutex::new(TorrentFiles::default())),
            parts: Parts::new(root.path().join(".parts")),
            part_ext: false,
            use_existing: false,
            preallocate: false,
        },
        wanted,
        open: None,
        paused: false,
        peers: vec![mapped],
        down_bps: None,
        up_bps: None,
        peer_limit: 0,
    };
    engine.call(|r| Command::Add(Box::new(spec), r)).await.expect("added");
    let mut rx = engine.snapshots();
    let limit = Duration::from_secs(if block_local { 5 } else { 30 });
    let finished = tokio::time::timeout(limit, rx.wait_for(|s| s.get(&key).is_some_and(|t| t.finished)))
        .await
        .is_ok();
    swarm.stop();
    finished
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mapped_local_peers_are_blocked() {
    let (allowed, blocked) = tokio::join!(finishes_from_mapped_peer(false), finishes_from_mapped_peer(true));
    assert!(allowed, "reachable when allowed");
    assert!(!blocked);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trackers_tell_our_address_of_each_kind() {
    let target = FileServer::start().await;
    target.put(
        "/six",
        b"d11:external ip16:\x20\x01\x0d\xb8\0\0\0\0\0\0\0\0\0\0\0\x01e".to_vec(),
    );
    target.put("/four", b"d11:external ip4:\x01\x02\x03\x04e".to_vec());
    target.put(
        "/mapped",
        b"d11:external ip16:\0\0\0\0\0\0\0\0\0\0\xff\xff\x05\x06\x07\x08e".to_vec(),
    );
    target.put("/none", b"d8:intervali5ee".to_vec());
    let app = HttpClient::new(&ClientConfig::default()).expect("client");
    let client = HttpClient::new(&Relay::client_config(&ClientConfig::default(), &Reach::lan(true))).expect("client");
    let relay = Relay::start(client, Reach::lan(true)).await.expect("relay");
    assert_eq!(relay.external_ips().len(), 0);
    for (path, known) in [
        ("six", "2001:db8::1"),
        ("four", "1.2.3.4 2001:db8::1"),
        ("mapped", "5.6.7.8 2001:db8::1"),
        ("none", "5.6.7.8 2001:db8::1"),
    ] {
        let route = relay.route([4; 20], &format!("{}/{path}", target.base()));
        let request = app.get(&format!("{route}?left=0"), &RequestOptions::default(), None);
        app.send(request).await.expect("answer");
        let ips: Vec<String> = relay.external_ips().iter().map(ToString::to_string).collect();
        assert_eq!(ips.join(" "), known, "after {path}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn redirects_never_reach_the_local_network() {
    let target = FileServer::start().await;
    target.put("/a", b"d8:intervali5e5:peers0:e".to_vec());
    let tracker = redirecting_tracker(&format!("{}/a", target.base())).await;
    let app = HttpClient::new(&ClientConfig::default()).expect("client");
    for (lan, hits) in [(true, 1), (false, 0)] {
        let client =
            HttpClient::new(&Relay::client_config(&ClientConfig::default(), &Reach::lan(lan))).expect("client");
        let relay = Relay::start(client, Reach::lan(lan)).await.expect("relay");
        let route = relay.route([3; 20], &tracker.url());
        target.reset_hits();
        let request = app.get(&format!("{route}?left=0"), &RequestOptions::default(), None);
        let _ = app.send(request).await;
        assert_eq!(target.hits(), hits, "local network allowed: {lan}");
    }
}
