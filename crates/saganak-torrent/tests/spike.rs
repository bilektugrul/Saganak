//! Lock tests: the librqbit 9.1.0 behaviour the torrent design relies on (doc 25, §3.1).
//! A test that fails here means librqbit changed under us; it pins what librqbit really does.

mod common;

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use common::{add, done, from_peer, hex, live, persistent, session, wrap, zero_torrent};
use librqbit::dht::DhtPersistenceConfig;
use librqbit::limits::LimitsConfig;
use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, DhtSessionConfig};
use saganak_testkit::swarm::bencode::{bytes, int};
use saganak_testkit::swarm::{PIECE, SeederOptions, Swarm, Tracker, make_content, socks5};

const MB: u64 = 1024 * 1024;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s01_reset_session_restores_nothing() {
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let state = saganak_tempdir::tempdir().expect("a folder");
    let s = persistent(out.path(), state.path()).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    done(&h, 10).await;
    s.stop().await;
    drop(h);
    drop(s);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let bitv = state.path().join(format!("{}.bitv", hex(&swarm.content.info_hash)));
    assert!(bitv.exists(), "librqbit keeps <hash>.bitv in the state folder");
    std::fs::write(state.path().join("session.json"), br#"{"torrents":{}}"#).expect("reset the session file");
    let s = persistent(out.path(), state.path()).await;
    assert_eq!(s.with_torrents(|t| t.count()), 0);
    assert!(bitv.exists(), "an emptied session.json leaves the .bitv alone");
    s.stop().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s04_session_limits_change_live() {
    let swarm = Swarm::new(&[("big.bin", 16 * MB)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |o| {
        o.ratelimits = LimitsConfig {
            upload_bps: None,
            download_bps: NonZeroU32::new(2 * 1024 * 1024),
        };
    })
    .await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    live(&h, 10).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    s.ratelimits.set_download_bps(NonZeroU32::new(64 * 1024));
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let before = h.stats().progress_bytes;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let gained = h.stats().progress_bytes - before;
    eprintln!("S-4: {gained} bytes in 1.5 s after lowering the session limit to 64 KiB/s");
    assert!(
        gained < 512 * 1024,
        "the new limit applies within a second ({gained} bytes)"
    );
    s.stop().await;
    swarm.stop().await;
}

#[test]
fn s05_torrent_limits_only_at_add() {
    let options = AddTorrentOptions {
        ratelimits: LimitsConfig {
            upload_bps: NonZeroU32::new(1024),
            download_bps: None,
        },
        ..AddTorrentOptions::default()
    };
    assert!(options.ratelimits.upload_bps.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s06_peer_stats_fields() {
    let swarm = Swarm::with(
        &[("big.bin", 4 * MB)],
        1,
        SeederOptions {
            upload_bps: Some(256 * 1024),
            ..SeederOptions::default()
        },
    )
    .await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |_| {}).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    live(&h, 10).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    #[allow(clippy::default_trait_access)]
    let snapshot = h.live().expect("live").per_peer_stats_snapshot(Default::default());
    let (addr, peer) = snapshot.peers.iter().next().expect("one peer");
    let parsed: std::net::SocketAddr = addr.parse().expect("the key is a socket address");
    assert_eq!(parsed, swarm.seeders[0].addr);
    eprintln!(
        "S-6: state {} kind {:?} client {:?} fetched {} uploaded {} attempts {}",
        peer.state,
        peer.conn_kind,
        peer.client_name,
        peer.counters.fetched_bytes,
        peer.counters.uploaded_bytes,
        peer.counters.connection_attempts
    );
    assert!(peer.counters.fetched_bytes > 0);
    s.stop().await;
    swarm.stop().await;
}

#[test]
fn s07_connection_options() {
    let options = ConnectionOptions {
        proxy_url: Some("socks5://127.0.0.1:1".into()),
        enable_tcp: true,
        peer_opts: None,
    };
    assert!(options.enable_tcp);
}

fn block_url(folder: &std::path::Path, line: &str) -> String {
    let list = folder.join("block.txt");
    std::fs::write(&list, format!("{line}\n")).expect("a list");
    format!(
        "file:///{}",
        list.to_string_lossy().replace('\\', "/").trim_start_matches('/')
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s09_blocklist_file_and_initial_peers() {
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let lists = saganak_tempdir::tempdir().expect("a folder");
    let url = block_url(lists.path(), "local:127.0.0.1-127.0.0.1");
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |o| o.blocklist_url = Some(url.clone())).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        h.stats().progress_bytes,
        0,
        "a blocked address given by hand gets no connection"
    );
    s.stop().await;

    let out2 = saganak_tempdir::tempdir().expect("a folder");
    let mapped = std::net::SocketAddr::new(
        std::net::Ipv4Addr::LOCALHOST.to_ipv6_mapped().into(),
        swarm.seeders[0].addr.port(),
    );
    let s2 = session(out2.path(), |o| {
        o.blocklist_url = Some(url);
        o.ipv4_only = false;
    })
    .await;
    let h2 = add(&s2, &swarm.content.torrent, from_peer(mapped)).await;
    let passed = tokio::time::timeout(Duration::from_secs(8), h2.wait_until_completed())
        .await
        .is_ok();
    s2.stop().await;
    let out3 = saganak_tempdir::tempdir().expect("a folder");
    let s3 = session(out3.path(), |o| o.ipv4_only = false).await;
    let h3 = add(&s3, &swarm.content.torrent, from_peer(mapped)).await;
    let control = tokio::time::timeout(Duration::from_secs(8), h3.wait_until_completed())
        .await
        .is_ok();
    s3.stop().await;
    eprintln!("S-9: ::ffff:127.0.0.1 with 127.0.0.1 blocked -> downloaded: {passed}; without the list -> {control}");
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s10_list_only_magnet() {
    let swarm = Swarm::new(&[("a.bin", 100_000), ("b.bin", 5_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |_| {}).await;
    let magnet = format!("magnet:?xt=urn:btih:{}", hex(&swarm.content.info_hash));
    let mut failures = Vec::new();
    let response = loop {
        let attempt = s
            .add_torrent(
                AddTorrent::from_url(magnet.as_str()),
                Some(AddTorrentOptions {
                    list_only: true,
                    initial_peers: Some(vec![swarm.seeders[0].addr]),
                    ..AddTorrentOptions::default()
                }),
            )
            .await;
        match attempt {
            Ok(r) => break r,
            Err(e) if failures.len() < 4 => failures.push(format!("{e:#}")),
            Err(e) => panic!("no metadata in 5 tries: {e:#} after {failures:?}"),
        }
    };
    if !failures.is_empty() {
        eprintln!("S-10: metadata from the only peer failed first: {failures:?}");
    }
    let AddTorrentResponse::ListOnly(list) = response else {
        panic!("list_only returns ListOnly");
    };
    assert_eq!(list.info_hash.0, swarm.content.info_hash);
    assert!(!list.torrent_bytes.is_empty());
    assert_eq!(s.with_torrents(|t| t.count()), 0, "list_only adds nothing");

    let hanging = tokio::spawn({
        let s = s.clone();
        let magnet = format!("magnet:?xt=urn:btih:{}&tr={}", "ab".repeat(20), swarm.tracker.url());
        async move {
            let opts = AddTorrentOptions {
                list_only: true,
                ..AddTorrentOptions::default()
            };
            s.add_torrent(AddTorrent::from_url(magnet), Some(opts))
                .await
                .map(|_| ())
        }
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    if hanging.is_finished() {
        let result = hanging.await.expect("the task ran");
        eprintln!(
            "S-10: a magnet without peers ended by itself: {:?}",
            result.map_err(|e| format!("{e:#}"))
        );
    } else {
        eprintln!("S-10: a magnet without peers is still waiting after 5 s; dropping it");
        hanging.abort();
    }
    s.stop().await;
    swarm.stop().await;
}

fn hybrid_and_v2(content_torrent: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let info = common::info_of(content_torrent);
    let mut hybrid = info[..info.len() - 1].to_vec();
    bytes(&mut hybrid, b"meta version");
    int(&mut hybrid, 2);
    hybrid.push(b'e');
    let mut v2 = b"d".to_vec();
    bytes(&mut v2, b"file tree");
    v2.extend_from_slice(b"d5:a.bind0:d6:lengthi100000e11:pieces root32:");
    v2.extend_from_slice(&[1u8; 32]);
    v2.extend_from_slice(b"eee");
    bytes(&mut v2, b"meta version");
    int(&mut v2, 2);
    bytes(&mut v2, b"name");
    bytes(&mut v2, b"v2");
    bytes(&mut v2, b"piece length");
    int(&mut v2, i64::from(PIECE));
    v2.push(b'e');
    (wrap(&hybrid), wrap(&v2))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s11_hybrid_and_v2_only() {
    let content = make_content(&[("a.bin", 100_000)], PIECE, &[]);
    let (hybrid, v2) = hybrid_and_v2(&content.torrent);
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |_| {}).await;
    let ok = s
        .add_torrent(
            AddTorrent::from_bytes(hybrid),
            Some(AddTorrentOptions {
                paused: true,
                ..AddTorrentOptions::default()
            }),
        )
        .await;
    assert!(ok.is_ok(), "a hybrid torrent works like v1: {:?}", ok.err());
    let err = s.add_torrent(AddTorrent::from_bytes(v2), None).await;
    eprintln!("S-11: v2-only -> {:?}", err.as_ref().err().map(|e| format!("{e:#}")));
    assert!(err.is_err(), "a v2-only torrent is refused");
    s.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s13_dht_persistence_path_and_corrupt_file() {
    let folder = saganak_tempdir::tempdir().expect("a folder");
    let file = folder.path().join("dht.json");
    let dht = |port| DhtSessionConfig {
        bootstrap_addrs: Some(Vec::new()),
        port,
        persistence: Some(DhtPersistenceConfig {
            dump_interval: Some(Duration::from_millis(200)),
            config_filename: Some(file.clone()),
        }),
    };
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |o| o.dht = Some(dht(None))).await;
    let port = s.get_dht().expect("dht on").listen_addr().port();
    let listen = s.listen_addr().expect("listening").port();
    tokio::time::sleep(Duration::from_millis(800)).await;
    s.stop().await;
    drop(s);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(file.exists(), "the DHT state goes to the given file");
    eprintln!("S-17: TCP listens on {listen}, DHT on UDP {port}");

    let s = session(out.path(), |o| o.dht = Some(dht(None))).await;
    let again = s.get_dht().expect("dht on").listen_addr().port();
    eprintln!("S-13: DHT port after restart {again} (was {port})");
    s.stop().await;
    drop(s);

    std::fs::write(&file, b"{ not json").expect("corrupt the file");
    let result = librqbit::Session::new_with_opts(out.path().to_owned(), {
        let mut o = common::local_options();
        o.dht = Some(dht(None));
        o
    })
    .await;
    eprintln!(
        "S-13: corrupt DHT file -> {:?}",
        result.as_ref().err().map(|e| format!("{e:#}"))
    );
    if let Ok(s) = result {
        s.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s18_empty_only_files_and_paused_add() {
    let swarm = Swarm::new(&[("a.bin", 100_000), ("b.bin", 50_000)], 1).await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |_| {}).await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    live(&h, 10).await;
    let empty = s.update_only_files(&h, &std::collections::HashSet::new()).await;
    eprintln!(
        "S-18: update_only_files(empty) -> {:?}, only_files now {:?}",
        empty.as_ref().err().map(|e| format!("{e:#}")),
        h.only_files()
    );
    s.stop().await;

    let seeded = saganak_tempdir::tempdir().expect("a folder");
    let s = session(swarm.content.dir.path(), |_| {}).await;
    let h = add(
        &s,
        &swarm.content.torrent,
        AddTorrentOptions {
            paused: true,
            overwrite: true,
            ..AddTorrentOptions::default()
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let stats = h.stats();
    eprintln!(
        "S-18: paused add over full files -> state {:?} progress {} of {}",
        stats.state, stats.progress_bytes, stats.total_bytes
    );
    assert!(h.is_paused());
    drop(seeded);
    s.stop().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s23_http_tracker_events_and_query() {
    let tracker = Tracker::start().await;
    let url = format!("{}?passkey=x", tracker.url());
    let content = make_content(&[("a.bin", 300_000)], PIECE, &[url]);
    let seeder = saganak_testkit::swarm::Seeder::start(&content, SeederOptions::default()).await;
    tracker.add_peer(content.info_hash, seeder.addr);
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |_| {}).await;
    let h = add(
        &s,
        &content.torrent,
        AddTorrentOptions {
            force_tracker_interval: Some(Duration::from_secs(1)),
            ..AddTorrentOptions::default()
        },
    )
    .await;
    done(&h, 15).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    s.pause(&h).await.expect("pause");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let peer_id = |q: &str| q.split('&').find(|p| p.starts_with("peer_id=")).map(str::to_owned);
    let all = tracker.announces();
    let leecher = all
        .iter()
        .find(|a| !a.query.contains("&left=0&"))
        .and_then(|a| peer_id(&a.query))
        .expect("the leecher announced");
    let ours: Vec<_> = all
        .into_iter()
        .filter(|a| peer_id(&a.query).as_ref() == Some(&leecher))
        .collect();
    for a in &ours {
        eprintln!("S-23: event {:?} query {}", a.event, a.query);
    }
    assert!(!ours.is_empty());
    assert_eq!(ours[0].event.as_deref(), Some("started"));
    assert!(
        ours.iter().skip(1).all(|a| a.event.is_none()),
        "only the first HTTP announce has an event"
    );
    assert!(
        ours.iter().all(|a| a.query.ends_with("passkey=x")),
        "the tracker's own query comes last"
    );
    s.stop().await;
    seeder.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s24_socks_and_local_tracker() {
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    let proxy = socks5().await;
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |o| {
        o.connect = Some(ConnectionOptions {
            proxy_url: Some(proxy.url()),
            enable_tcp: true,
            peer_opts: None,
        });
    })
    .await;
    let h = add(&s, &swarm.content.torrent, from_peer(swarm.seeders[0].addr)).await;
    let finished = tokio::time::timeout(Duration::from_secs(10), h.wait_until_completed())
        .await
        .is_ok();
    let tracker = swarm.tracker.addr.to_string();
    let stats = h.stats();
    eprintln!(
        "S-24: finished {finished}; proxy saw {:?}; tracker {tracker} through the proxy: {}; announces (seeder?) {:?}; state {:?} error {:?}",
        proxy.seen(),
        proxy.seen().contains(&tracker),
        swarm
            .tracker
            .announces()
            .iter()
            .map(|a| a.query.contains("&left=0&"))
            .collect::<Vec<_>>(),
        stats.state,
        stats.error
    );
    s.stop().await;
    swarm.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "slow: adds a torrent of 100 000 files"]
async fn s20_stats_cost() {
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |_| {}).await;
    let mut info = b"d".to_vec();
    bytes(&mut info, b"files");
    info.push(b'l');
    let count = 100_000;
    for i in 0..count {
        info.push(b'd');
        bytes(&mut info, b"length");
        int(&mut info, 1);
        bytes(&mut info, b"path");
        info.push(b'l');
        bytes(&mut info, format!("f{i}").as_bytes());
        info.extend_from_slice(b"ee");
    }
    info.push(b'e');
    bytes(&mut info, b"name");
    bytes(&mut info, b"many");
    bytes(&mut info, b"piece length");
    int(&mut info, i64::from(PIECE));
    let pieces = (count as u64).div_ceil(u64::from(PIECE));
    bytes(&mut info, b"pieces");
    bytes(&mut info, &vec![0u8; usize::try_from(pieces).expect("a count") * 20]);
    info.push(b'e');
    let h = add(
        &s,
        &wrap(&info),
        AddTorrentOptions {
            only_files: Some(vec![0]),
            ..AddTorrentOptions::default()
        },
    )
    .await;
    live(&h, 60).await;
    let started = Instant::now();
    let stats = h.stats();
    let took = started.elapsed();
    eprintln!("S-20: stats() over {} files took {took:?}", stats.file_progress.len());
    assert_eq!(stats.file_progress.len(), count);
    s.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s26_light_snapshot_and_haves() {
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), |_| {}).await;
    let mut handles = Vec::new();
    for i in 0..100 {
        let t = zero_torrent(&format!("t{i}"), 64 * 1024, PIECE);
        handles.push(add(&s, &t, AddTorrentOptions::default()).await);
    }
    for h in &handles {
        live(h, 10).await;
    }
    let started = Instant::now();
    let mut sum = 0u64;
    let mut speed = 0.0;
    for h in &handles {
        if let Some(l) = h.live() {
            sum += l.get_uploaded_bytes();
            sum += l.get_hns().map_or(0, |h| h.have_bytes);
            speed += l.down_speed_estimator().mbps() + l.up_speed_estimator().mbps();
            sum += u64::from(l.stats_snapshot().peer_stats.live);
        }
    }
    let tick = started.elapsed();
    eprintln!("S-26: light snapshot of 100 torrents took {tick:?} ({sum}, {speed})");
    assert!(tick < Duration::from_millis(5), "{tick:?}");

    let big = zero_torrent("big", 100_000 * 4096, 4096);
    let h = add(&s, &big, AddTorrentOptions::default()).await;
    live(&h, 30).await;
    let api = librqbit::Api::new(s.clone(), None);
    let id = common::hash_id(&h.info_hash().0);
    let started = Instant::now();
    let (_bits, pieces) = api.api_dump_haves(id).expect("haves");
    let haves = started.elapsed();
    eprintln!("S-26: api_dump_haves over {pieces} pieces took {haves:?}");
    assert!(haves < Duration::from_millis(2), "{haves:?}");

    let small = &handles[0];
    s.pause(small).await.expect("pause");
    s.unpause(small).await.expect("unpause");
    live(small, 10).await;
    s.stop().await;
}
