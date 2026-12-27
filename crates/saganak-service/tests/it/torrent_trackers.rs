#![allow(clippy::unwrap_used)]

use std::time::Duration;

use crate::common::{item, open, quiet_settings};
use saganak_domain::settings::Settings;
use saganak_service::torrent::TorrentSource;
use saganak_testkit::FileServer;
use saganak_testkit::swarm::{PIECE, Tracker, made_private, make_content};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listed_trackers_hear_of_public_torrents_only() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (own, listed) = (Tracker::start().await, Tracker::start().await);
    let settings = Settings {
        torrent_extra_trackers: listed.url(),
        ..quiet_settings()
    };
    let app = open(dir.path(), Some(&settings), true);
    let open_one = make_content(&[("a.bin", 1_000)], PIECE, &[own.url()]).torrent;
    let private = made_private(&make_content(&[("b.bin", 2_000)], PIECE, &[own.url()]).torrent);
    let private = TorrentSource::File(private);
    let private = app
        .service
        .add_torrent(item(private, &app.out.join("b")))
        .await
        .unwrap();
    assert!(private.torrent.unwrap().private);
    let public = app
        .service
        .add_torrent(item(TorrentSource::File(open_one), &app.out.join("a")))
        .await
        .unwrap();
    let hash = public.torrent.unwrap().hash.unwrap().v1.unwrap();
    for _ in 0..200 {
        if own.announces().iter().any(|a| a.info_hash != hash) && !listed.announces().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        own.announces().iter().any(|a| a.info_hash != hash),
        "the private one ran"
    );
    let heard = listed.announces();
    assert!(
        !heard.is_empty() && heard.iter().all(|a| a.info_hash == hash),
        "{heard:?}"
    );

    app.service
        .update_settings(|s| s.torrent_extra_trackers = String::new());
    let text = app.service.tracker_text(public.id).unwrap();
    assert!(
        text.contains(&listed.url()),
        "it stays when the list is emptied: {text}"
    );
    app.service.set_trackers(public.id, &own.url()).await.unwrap();
    app.service.update_settings(|s| s.torrent_extra_trackers = listed.url());
    app.service.pause(&[public.id]);
    tokio::time::sleep(Duration::from_secs(1)).await;
    app.service.resume(&[public.id]);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let text = app.service.tracker_text(public.id).unwrap();
    assert!(!text.contains(&listed.url()), "one taken out by hand stays out: {text}");
    app.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_public_list_is_downloaded_and_a_bad_one_changes_nothing() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let server = FileServer::start().await;
    server.put(
        "/list",
        b"udp://one.example:1/announce\n\nhttp://two.example/announce\n".to_vec(),
    );
    assert_eq!(app.service.public_trackers_status(), None);
    app.service.update_settings(|s| {
        s.torrent_public_trackers = true;
        s.torrent_public_trackers_url = format!("{}/list", server.base());
    });
    app.service.refresh_public_trackers().await;
    let status = app.service.public_trackers_status().unwrap();
    assert_eq!((status.count, status.error), (2, None));
    server.put("/list", b"<html>gone</html>".to_vec());
    app.service.refresh_public_trackers().await;
    let status = app.service.public_trackers_status().unwrap();
    assert_eq!(status.count, 2);
    assert!(status.error.is_some());
    app.service.shutdown().await;
}
