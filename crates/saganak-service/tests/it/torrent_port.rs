#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::Duration;

use crate::common::{App, open_behind, quiet_settings};
use saganak_domain::settings::Settings;
use saganak_service::Router;
use saganak_service::torrent::PortMapping;
use saganak_testkit::swarm::Swarm;
use tokio::net::UdpSocket;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

#[derive(Debug, PartialEq, Eq)]
struct Asked {
    port: u16,
    udp: bool,
    opens: bool,
}

/// A router that knows NAT-PMP and gives `shift` more than the port asked for; tells what it was asked.
async fn router(shift: u16) -> (Router, UnboundedReceiver<Asked>) {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mapper = Some(socket.local_addr().unwrap());
    let (tx, rx) = unbounded_channel();
    tokio::spawn(async move {
        let mut buf = [0; 100];
        while let Ok((_, from)) = socket.recv_from(&mut buf).await {
            let mut answer = vec![0, 0x80 | buf[1], 0, 1, 0, 0, 0, 1];
            if buf[0] == 0 {
                let port = u16::from_be_bytes([buf[4], buf[5]]);
                let _ = tx.send(Asked {
                    port,
                    udp: buf[1] == 1,
                    opens: buf[8..12] != [0; 4],
                });
                answer[3] = 0;
                answer.extend(port.to_be_bytes());
                answer.extend(port.wrapping_add(shift).to_be_bytes());
                answer.extend(&buf[8..12]);
            }
            let _ = socket.send_to(&answer, from).await;
        }
    });
    (Router { mapper, public: false }, rx)
}

async fn started(dir: &Path, router: Router) -> (App, Swarm) {
    let settings = Settings {
        torrent_incoming: true,
        torrent_stop_engine_idle: false,
        ..quiet_settings()
    };
    let app = open_behind(dir, Some(&settings), true, router);
    let swarm = Swarm::new(&[("a.bin", 1_000)], 0).await;
    app.run(&swarm).await;
    (app, swarm)
}

async fn becomes(app: &App, expected: PortMapping) {
    for _ in 0..200 {
        if app.service.port_mapping() == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{:?} instead of {expected:?}", app.service.port_mapping());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_router_opens_the_port_and_closes_it_at_the_end() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (router, mut asked) = router(0).await;
    let (app, swarm) = started(dir.path(), router).await;
    becomes(&app, PortMapping::Open).await;
    let status = app.service.torrent_status().unwrap();
    let port = status.listen.unwrap().port();
    assert_eq!(status.port_mapped, Some(true));
    for udp in [false, true] {
        assert_eq!(asked.recv().await, Some(Asked { port, udp, opens: true }));
    }
    app.service.shutdown().await;
    for udp in [false, true] {
        assert_eq!(
            asked.recv().await,
            Some(Asked {
                port,
                udp,
                opens: false
            })
        );
    }
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_port_than_asked_for_is_given_back() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (router, mut asked) = router(1).await;
    let (app, swarm) = started(dir.path(), router).await;
    becomes(&app, PortMapping::Failed).await;
    assert!(asked.recv().await.unwrap().opens);
    assert!(!asked.recv().await.unwrap().opens);
    app.service.shutdown().await;
    swarm.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_public_networks_router_is_not_asked_unless_allowed() {
    let dir = saganak_tempdir::tempdir().unwrap();
    let (router, mut asked) = router(0).await;
    let (app, swarm) = started(dir.path(), Router { public: true, ..router }).await;
    becomes(&app, PortMapping::PublicNetwork).await;
    assert!(asked.try_recv().is_err());
    app.service.update_settings(|s| s.torrent_map_public_networks = true);
    becomes(&app, PortMapping::Open).await;
    app.service.shutdown().await;
    swarm.stop();
}
