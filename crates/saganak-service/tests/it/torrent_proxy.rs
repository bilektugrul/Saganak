#![allow(clippy::unwrap_used)]

use std::time::Duration;

use crate::common::{item, open, quiet_settings};
use saganak_domain::download::Status;
use saganak_domain::settings::{ProxyMode, Settings};
use saganak_domain::torrent::{TorrentProxy, WaitReason};
use saganak_service::torrent::TorrentSource;
use saganak_testkit::swarm::{Swarm, TestProxy, UdpTracker, http_connect, socks4, socks5};
use saganak_torrent::meta::{Rewrite, rewrite};

fn through(proxy: String) -> Settings {
    Settings {
        proxy_mode: ProxyMode::Manual,
        proxy_url: proxy,
        ..quiet_settings()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn peers_and_trackers_go_through_a_socks5_proxy() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let proxy = socks5().await;
    let app = open(dir.path(), Some(&through(proxy.url())), true);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let udp = UdpTracker::start(&[]).await;
    let tiers = [vec![swarm.tracker.url()], vec![udp.url()]];
    let own = Rewrite {
        trackers: &tiers,
        web_seeds: &[],
    };
    let torrent = rewrite(&swarm.content.torrent, &own).unwrap();
    let source = TorrentSource::File(torrent);
    let id = app.service.add_torrent(item(source, &app.out)).await.unwrap().id;
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    let (peer, tracker) = (swarm.seeders[0].addr.to_string(), swarm.tracker.addr.to_string());
    let seen = proxy.seen();
    assert!(seen.contains(&peer) && seen.contains(&tracker), "{seen:?}");
    assert!(
        seen.iter().all(|t| *t == peer || *t == tracker),
        "nobody else is asked: {seen:?}"
    );
    assert!(app.log_text().await.contains("UdpBehindProxy"));
    assert_eq!(udp.seen().connects, 0);
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_and_socks4_proxies_carry_torrents() {
    let carried = async |proxy: TestProxy| {
        let dir = saganak_tempdir::tempdir().unwrap();
        let app = open(dir.path(), Some(&through(proxy.url())), true);
        let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
        let id = app.run(&swarm).await;
        app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
        let (peer, tracker) = (swarm.seeders[0].addr.to_string(), swarm.tracker.addr.to_string());
        let seen = proxy.seen();
        assert!(seen.contains(&peer) && seen.contains(&tracker), "{seen:?}");
        app.service.shutdown().await;
        swarm.stop();
    };
    tokio::join!(carried(http_connect().await), carried(socks4().await));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_trackers_go_through_the_proxy_when_asked() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let proxy = socks5().await;
    let settings = Settings {
        torrent_proxy: TorrentProxy::TrackersOnly,
        ..through(proxy.url())
    };
    let app = open(dir.path(), Some(&settings), true);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let tiers = [
        vec![swarm.tracker.url()],
        vec!["udp://tracker.example:6969/announce".into()],
    ];
    let own = Rewrite {
        trackers: &tiers,
        web_seeds: &[],
    };
    let source = TorrentSource::File(rewrite(&swarm.content.torrent, &own).unwrap());
    let id = app.service.add_torrent(item(source, &app.out)).await.unwrap().id;
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    let seen = proxy.seen();
    assert!(
        !seen.is_empty() && seen.iter().all(|t| *t == swarm.tracker.addr.to_string()),
        "{seen:?}"
    );
    assert!(app.log_text().await.contains("UdpBehindProxy"));
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_magnet_is_looked_up_through_the_proxy() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let proxy = socks5().await;
    let app = open(dir.path(), Some(&through(proxy.url())), true);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let lookup = app.service.torrent_lookup(&swarm.magnet()).unwrap();
    let found = tokio::time::timeout(Duration::from_secs(30), lookup.result).await;
    assert!(found.unwrap().unwrap().is_ok());
    assert!(proxy.seen().contains(&swarm.seeders[0].addr.to_string()));
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn torrents_wait_for_a_proxy_that_can_carry_them() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let proxy = socks5().await;
    let app = open(dir.path(), Some(&through("https://127.0.0.1:1".into())), true);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let id = app.run(&swarm).await;
    let held = app.wait_for(id, "held", |d| d.status == Status::WaitingNetwork).await;
    assert_eq!(held.torrent.unwrap().wait, Some(WaitReason::ProxyUnsupported));
    app.service.update_settings(|s| {
        s.proxy_url = String::new();
        s.torrent_proxy = TorrentProxy::Required;
    });
    app.wait_for(id, "no proxy", |d| {
        d.torrent.as_ref().unwrap().wait == Some(WaitReason::ProxyMissing)
    })
    .await;
    app.service.update_settings(|s| s.proxy_url = proxy.url());
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    assert!(proxy.seen().contains(&swarm.seeders[0].addr.to_string()));
    app.service.shutdown().await;
    swarm.stop();
}
