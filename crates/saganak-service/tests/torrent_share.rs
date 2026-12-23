#![cfg(all(windows, feature = "torrent"))]
#![allow(clippy::unwrap_used)]

mod common;

use common::{open, quiet_settings};
use saganak_domain::download::Status;
use saganak_domain::settings::Settings;
use saganak_store::keys;
use saganak_testkit::swarm::Swarm;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_port_opens_before_the_firewall_answer() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let settings = Settings {
        torrent_incoming: true,
        torrent_lan_peers: false,
        ..quiet_settings()
    };
    let app = open(dir.path(), Some(&settings), false);
    let swarm = Swarm::new(&[("a.bin", 100_000)], 1).await;
    assert!(!app.service.firewall_question(), "nothing to ask without an engine");
    let id = app.run(&swarm).await;
    app.wait_for(id, "running", |d| d.status == Status::Downloading).await;
    assert!(app.service.firewall_question());
    assert_eq!(
        app.db.values().get(keys::TORRENT_PORT).unwrap(),
        None,
        "no port was tried"
    );
    app.service.shutdown().await;
    swarm.stop().await;
}
