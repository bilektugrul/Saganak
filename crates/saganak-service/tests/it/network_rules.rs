//! Downloads that wait for a network their rule allows.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use saganak_domain::download::{NetworkChoice, Status};
use saganak_domain::network::{NetColumn, NetworkRule, NetworkState, TransferKind};
use saganak_ipc::Message;
use saganak_service::{Hold, remote};
use saganak_testkit::{Config, FileServer, Reply, TestServer, sample_data};
use tokio::sync::watch;

use crate::service::{OFFLINE, ONLINE, item, log_text, make_zip, slow_source, start, wait_live, wait_status};

const PUBLIC: NetworkState = NetworkState { public: true, ..ONLINE };

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_holds_a_running_download() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let data = sample_data(4 << 20);
    let server = TestServer::start(data.clone(), slow_source()).await;
    let app = start(dir.path(), ONLINE, |s| {
        s.set_cell(TransferKind::Web, NetColumn::Metered, false);
    });
    let mut d = item(&server.url(), "held.bin", &dir.path().join("out"));
    d.connections = 1;
    let id = app.service.enqueue(vec![d])[0].id;
    wait_live(&app, id, 500_000).await;
    assert_eq!(app.service.network_hold(id), Hold::None);
    app.network.send_modify(|n| n.unmetered = false);
    wait_status(&app, id, Status::WaitingNetwork).await;
    assert_eq!(app.service.network_hold(id), Hold::Rule(vec![NetColumn::Metered]));
    server.set(|c| c.chunk_delay = Duration::ZERO);
    app.network.send_modify(|n| n.unmetered = true);
    let done = wait_status(&app, id, Status::Completed).await;
    assert_eq!(std::fs::read(done.file_ref.unwrap()).unwrap(), data);
    let log = log_text(&app).await;
    assert!(log.contains("network rule: metered connection"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_public_network_holds_only_what_the_rule_says() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let server = TestServer::start(sample_data(50_000), Config::default()).await;
    let mut app = start(dir.path(), PUBLIC, |s| {
        s.set_cell(TransferKind::Web, NetColumn::Public, false);
    });
    let id = app
        .service
        .enqueue(vec![item(&server.url(), "p.bin", &dir.path().join("out"))])[0]
        .id;
    wait_status(&app, id, Status::WaitingNetwork).await;
    assert_eq!(server.requests().len(), 0);
    // The settings are listened to even when nobody tells about the network any more.
    app.network = watch::Sender::new(PUBLIC);
    app.service
        .update_settings(|s| s.set_cell(TransferKind::Web, NetColumn::Public, true));
    wait_status(&app, id, Status::Completed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_download_can_ignore_the_rule() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let fast = TestServer::start(sample_data(50_000), Config::default()).await;
    let slow = TestServer::start(sample_data(4 << 20), slow_source()).await;
    let app = start(dir.path(), PUBLIC, |s| {
        s.set_cell(TransferKind::Web, NetColumn::Public, false);
    });
    let out = dir.path().join("out");
    let anywhere = || NetworkChoice::Own(NetworkRule::default());
    let ids: Vec<_> = app
        .service
        .enqueue(vec![item(&fast.url(), "a.bin", &out), item(&fast.url(), "b.bin", &out)])
        .iter()
        .map(|d| d.id)
        .collect();
    for id in &ids {
        wait_status(&app, *id, Status::WaitingNetwork).await;
    }
    app.service.set_network(ids[0], anywhere());
    wait_status(&app, ids[0], Status::Completed).await;
    assert_eq!(app.service.download(ids[1]).unwrap().status, Status::WaitingNetwork);

    let mut own = item(&slow.url(), "c.bin", &out);
    own.connections = 1;
    own.network = anywhere();
    let id = app.service.enqueue(vec![own])[0].id;
    wait_live(&app, id, 500_000).await;
    app.service.set_network(id, NetworkChoice::default());
    wait_status(&app, id, Status::WaitingNetwork).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archive_goes_on_with_the_file_it_was_held_in() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (small, big) = (sample_data(10_000), sample_data(400_000));
    let archive = make_zip(&[("one.bin", &small, false), ("two.bin", &big, false)]);
    let server = FileServer::start().await;
    let stalls = Arc::new(AtomicBool::new(true));
    let stalling = Arc::clone(&stalls);
    server.route("/pack.zip", move |_, _| Reply {
        stall_after: stalling.load(Ordering::SeqCst).then_some(100_000),
        ..Reply::ok(archive.clone())
    });
    let out = dir.path().join("out");
    let app = start(dir.path(), ONLINE, |s| {
        s.set_cell(TransferKind::Web, NetColumn::Metered, false);
    });
    let mut d = item(&format!("{}/pack.zip", server.base()), "pack.zip", &out);
    d.zip_pick = vec!["one.bin".into(), "two.bin".into()];
    let id = app.service.enqueue(vec![d])[0].id;
    wait_live(&app, id, 50_000).await;
    app.network.send_modify(|n| n.unmetered = false);
    wait_status(&app, id, Status::WaitingNetwork).await;
    stalls.store(false, Ordering::SeqCst);
    app.network.send_modify(|n| n.unmetered = true);
    wait_status(&app, id, Status::Completed).await;
    let folder = out.join("pack");
    assert_eq!(std::fs::read(folder.join("one.bin")).unwrap(), small);
    assert_eq!(std::fs::read(folder.join("two.bin")).unwrap(), big);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2, "no half file is left");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_remote_control_tells_a_rule_from_a_lost_connection() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = start(dir.path(), OFFLINE, |s| {
        s.set_cell(TransferKind::Web, NetColumn::Public, false);
    });
    let id = app
        .service
        .enqueue(vec![item("http://127.0.0.1:9/a.bin", "a.bin", &dir.path().join("out"))])[0]
        .id;
    wait_status(&app, id, Status::WaitingNetwork).await;
    let rule_waits = || {
        let runtime = tokio::runtime::Handle::current();
        let list = remote::answer(&app.service, &Message::List, &runtime).unwrap();
        list.downloads.unwrap()[0].rule_waits
    };
    assert!(!rule_waits());
    app.network.send_replace(PUBLIC);
    assert!(rule_waits());
}
