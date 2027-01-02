use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use saganak_testkit::swarm::{Behaviour, PIECE, Peer, PeerOptions, Served, fetch, make_content};

const LONG: Duration = Duration::from_secs(20);

fn anywhere() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

async fn peer(content: &Arc<Served>, behaviour: Behaviour) -> Peer {
    let options = PeerOptions {
        behaviour,
        ..PeerOptions::default()
    };
    Peer::serve(anywhere(), Arc::clone(content), options)
        .await
        .expect("a peer on a free port")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_serves_what_it_has() {
    let content = make_content(&[("a.bin", 200_000), ("dir/b.bin", 33_333)], 4 * PIECE, &[]);
    let served = Served::of(&content);
    assert_eq!(served.info_hash, content.info_hash);
    let peer = peer(&served, Behaviour::Honest).await;
    assert_eq!(fetch(peer.addr, &served, LONG).await, 233_333);
    let shown = peer.shown();
    assert_eq!((shown.connections, shown.uploaded), (1, 233_333));
    assert_eq!(shown.requests.len(), 233_333_usize.div_ceil(PIECE as usize));
    assert_eq!(shown.broken, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_corrupt_piece_is_the_only_one_that_is_wrong() {
    let served = Served::made_up(u64::from(5 * PIECE) - 7, PIECE, 1);
    let peer = peer(&served, Behaviour::Corrupt { piece: 2 }).await;
    assert_eq!(fetch(peer.addr, &served, LONG).await, u64::from(4 * PIECE) - 7);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_that_hung_up_is_there_the_next_time() {
    let served = Served::made_up(u64::from(PIECE), PIECE, 2);
    let peer = peer(&served, Behaviour::HangsUp { times: 2 }).await;
    assert_eq!(fetch(peer.addr, &served, LONG).await, u64::from(PIECE));
    assert_eq!(peer.shown().connections, 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_reaches_the_connections_there_are() {
    let served = Served::made_up(u64::from(4 * PIECE), PIECE, 3);
    let peer = peer(&served, Behaviour::Refuses).await;
    let fetching = tokio::spawn({
        let (addr, served) = (peer.addr, Arc::clone(&served));
        async move { fetch(addr, &served, LONG).await }
    });
    while peer.shown().ids.is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(peer.shown().uploaded, 0);
    peer.behave(Behaviour::Honest);
    assert_eq!(fetching.await.unwrap(), served.total);
    assert_eq!(peer.shown().connections, 1);
}
