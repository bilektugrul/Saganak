#![allow(clippy::unwrap_used)]

use std::time::Duration;

use crate::common::{item, open, quiet_settings};
use saganak_domain::download::Status;
use saganak_service::torrent::TorrentSource;
use saganak_testkit::FileServer;
use saganak_testkit::swarm::Swarm;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_listed_peer_is_not_connected_to() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let app = open(dir.path(), Some(&quiet_settings()), true);
    let server = FileServer::start().await;
    server.put("/list", b"All of this computer:127.0.0.0-127.255.255.255\n".to_vec());
    let url = format!("{}/list", server.base());
    app.service.update_settings(|s| s.torrent_ip_filter_url = url.clone());
    app.service.refresh_ip_filter().await;
    let status = app.service.ip_filter_status().unwrap();
    assert_eq!((status.ranges, status.error.as_deref()), (1, None));

    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    let source = TorrentSource::File(swarm.content.torrent.clone());
    let id = app.service.add_torrent(item(source, &app.out)).await.unwrap().id;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let held = app.service.download(id).unwrap();
    assert_eq!((held.downloaded_bytes, held.finished_at), (0, None));

    server.put("/list", b"nothing useful".to_vec());
    app.service.refresh_ip_filter().await;
    let status = app.service.ip_filter_status().unwrap();
    assert_eq!(status.ranges, 1, "the list from before stays");
    assert!(status.error.is_some());

    app.service.update_settings(|s| s.torrent_ip_filter_url = String::new());
    app.wait_for(id, "finished", |d| d.status == Status::Completed).await;
    assert_eq!(app.service.ip_filter_status(), None);
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listed_trackers_are_left_out_only_when_asked() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let list = dir.path().join("list.dat");
    std::fs::write(&list, "127.0.0.1 - 127.0.0.1 , 0 , here\n").unwrap();
    let mut settings = quiet_settings();
    settings.torrent_ip_filter_path = Some(list.to_string_lossy().into_owned());
    settings.torrent_ip_filter_trackers = true;
    let app = open(dir.path(), Some(&settings), true);
    app.service.refresh_ip_filter().await;
    app.service.shutdown().await;
    drop(app);
    // After a restart the copy counts, whatever became of the list.
    std::fs::remove_file(&list).unwrap();
    let app = open(dir.path(), None, true);
    let swarm = Swarm::new(&[("a.bin", 200_000)], 1).await;
    app.run(&swarm).await;
    for _ in 0..100 {
        if app.log_text().await.contains("BlockedAddress") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(app.log_text().await.contains("BlockedAddress"));
    app.service.shutdown().await;
    swarm.stop();
}
