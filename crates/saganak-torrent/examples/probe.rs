//! Hand-run checks of librqbit behaviour that automatic tests can't cover (doc 25, §3.2).
//!
//! cargo run -p saganak-torrent --example probe -- <utp-crash [minutes] | utp-v4 | bind <interface> | upnp>

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use librqbit::{AddTorrent, AddTorrentOptions, ListenerMode, ListenerOptions, Session, SessionOptions};
use saganak_testkit::swarm::{PIECE, make_content};

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("utp-crash") => utp_crash(args.get(1).and_then(|m| m.parse().ok()).unwrap_or(10)).await,
        Some("utp-v4") => utp_v4().await,
        Some("bind") => bind(args.get(1).expect("an interface name")).await,
        Some("upnp") => upnp().await,
        _ => eprintln!("usage: probe <utp-crash [minutes] | utp-v4 | bind <interface> | upnp>"),
    }
}

async fn session(
    folder: &Path,
    mode: ListenerMode,
    listen: &str,
    change: impl FnOnce(&mut SessionOptions),
) -> Arc<Session> {
    let mut options = SessionOptions {
        dht: None,
        disable_local_service_discovery: true,
        listen: Some(ListenerOptions {
            mode,
            listen_addr: listen.parse().expect("an address"),
            ..ListenerOptions::default()
        }),
        ..SessionOptions::default()
    };
    change(&mut options);
    Session::new_with_opts(folder.to_owned(), options)
        .await
        .expect("a session")
}

async fn seed(folder: &Path, torrent: &[u8], mode: ListenerMode, listen: &str) -> Arc<Session> {
    let s = session(folder, mode, listen, |_| {}).await;
    let h = s
        .add_torrent(
            AddTorrent::from_bytes(torrent.to_vec()),
            Some(AddTorrentOptions {
                overwrite: true,
                ..AddTorrentOptions::default()
            }),
        )
        .await
        .expect("seed")
        .into_handle()
        .expect("a handle");
    h.wait_until_completed().await.expect("complete");
    s
}

/// S-8: µTP-only transfers between two sessions over and over; a crash or hang ends the probe.
async fn utp_crash(minutes: u64) {
    let content = make_content(&[("big.bin", 64 * 1024 * 1024)], PIECE, &[]);
    let seeder = seed(
        content.dir.path(),
        &content.torrent,
        ListenerMode::UtpOnly,
        "127.0.0.1:0",
    )
    .await;
    let peer = seeder.listen_addr().expect("listening");
    let until = Instant::now() + Duration::from_secs(minutes * 60);
    let mut rounds = 0;
    while Instant::now() < until {
        let out = saganak_tempdir::tempdir().expect("a folder");
        let s = session(out.path(), ListenerMode::UtpOnly, "127.0.0.1:0", |o| {
            o.connect = Some(librqbit::ConnectionOptions {
                enable_tcp: false,
                ..librqbit::ConnectionOptions::default()
            });
        })
        .await;
        let started = Instant::now();
        let h = s
            .add_torrent(
                AddTorrent::from_bytes(content.torrent.clone()),
                Some(AddTorrentOptions {
                    initial_peers: Some(vec![peer]),
                    ..AddTorrentOptions::default()
                }),
            )
            .await
            .expect("add")
            .into_handle()
            .expect("a handle");
        match tokio::time::timeout(Duration::from_secs(120), h.wait_until_completed()).await {
            Ok(Ok(())) => {}
            other => panic!("round {rounds}: µTP transfer failed: {other:?}"),
        }
        rounds += 1;
        println!("round {rounds}: 64 MiB over µTP in {:?}", started.elapsed());
        s.stop().await;
    }
    println!("S-8: {rounds} µTP rounds in {minutes} min without a crash");
    seeder.stop().await;
}

/// S-17: does a uTP listener on 0.0.0.0 accept IPv4 peers.
async fn utp_v4() {
    let content = make_content(&[("a.bin", 4 * 1024 * 1024)], PIECE, &[]);
    let seeder = seed(content.dir.path(), &content.torrent, ListenerMode::UtpOnly, "0.0.0.0:0").await;
    let port = seeder.listen_addr().expect("listening").port();
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), ListenerMode::UtpOnly, "127.0.0.1:0", |o| {
        o.connect = Some(librqbit::ConnectionOptions {
            enable_tcp: false,
            ..librqbit::ConnectionOptions::default()
        });
    })
    .await;
    let h = s
        .add_torrent(
            AddTorrent::from_bytes(content.torrent.clone()),
            Some(AddTorrentOptions {
                initial_peers: Some(vec![([127, 0, 0, 1], port).into()]),
                ..AddTorrentOptions::default()
            }),
        )
        .await
        .expect("add")
        .into_handle()
        .expect("a handle");
    let ok = tokio::time::timeout(Duration::from_secs(20), h.wait_until_completed())
        .await
        .is_ok();
    println!("S-17: µTP listener on 0.0.0.0 -> IPv4 peer finished: {ok}");
    s.stop().await;
    seeder.stop().await;
}

/// S-7: binding to a network interface by name (librqbit has no option for a source address).
async fn bind(interface: &str) {
    let out = saganak_tempdir::tempdir().expect("a folder");
    let result = Session::new_with_opts(
        out.path().to_owned(),
        SessionOptions {
            dht: None,
            disable_local_service_discovery: true,
            bind_device_name: Some(interface.to_owned()),
            ..SessionOptions::default()
        },
    )
    .await;
    match result {
        Ok(s) => {
            println!("S-7: session bound to {interface}, listening on {:?}", s.listen_addr());
            s.stop().await;
        }
        Err(e) => println!("S-7: binding to {interface} failed: {e:#}"),
    }
}

/// S-19: turns on router port forwarding for a minute; watch the router and the log.
async fn upnp() {
    let out = saganak_tempdir::tempdir().expect("a folder");
    let s = session(out.path(), ListenerMode::TcpOnly, "0.0.0.0:0", |o| {
        if let Some(l) = o.listen.as_mut() {
            l.enable_upnp_port_forwarding = true;
        }
    })
    .await;
    println!(
        "S-19: listening on {:?} with UPnP on; check the router's port mappings now",
        s.listen_addr()
    );
    tokio::time::sleep(Duration::from_secs(60)).await;
    s.stop().await;
}
