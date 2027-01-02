//! The other side: one of the tests' own peers for each line of a list.

use std::collections::HashMap;
use std::time::Duration;

use saganak_testkit::swarm::{Behaviour, Peer, PeerOptions};

use crate::{made_up, number, unix_ms};

/// Lines are `<address> <bytes> <piece> <seed>` and, for one that chokes half of every minute, how many
/// milliseconds into its minute it begins.
pub async fn run(list: &str) {
    let mut contents = HashMap::new();
    let mut peers = Vec::new();
    let lines = std::fs::read_to_string(list).expect("a list of peers");
    for line in lines.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [addr, total, piece, seed, ref shift @ ..] = words[..] else {
            panic!("no peer: {line}");
        };
        let content = contents
            .entry((total, piece, seed))
            .or_insert_with(|| made_up(total, piece, seed));
        let behaviour = shift.first().map_or(Behaviour::Honest, |shift| Behaviour::Chokes {
            open: Duration::from_secs(30),
            closed: Duration::from_secs(30),
            shift: Duration::from_millis(number(shift)),
        });
        let options = PeerOptions {
            behaviour,
            ..PeerOptions::default()
        };
        let addr = addr.parse().expect("an address");
        peers.push(
            Peer::serve(addr, content.clone(), options)
                .await
                .expect("the peer listens"),
        );
    }
    println!("ready {}", unix_ms());
    std::future::pending::<()>().await;
}
