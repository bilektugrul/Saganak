//! A tracker asked over UDP that can misbehave the way others on the internet do.

use std::collections::{HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

/// What is wrong with the answer to an announce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Oddity {
    Silent,
    /// It comes from another port than the one asked.
    FromElsewhere,
    WrongTransaction,
    /// The tracker says "not registered".
    Refuse,
}

#[derive(Clone, Debug, Default)]
pub struct UdpSeen {
    pub connects: usize,
    /// Whole packets, oldest first.
    pub announces: Vec<Vec<u8>>,
    pub scrapes: usize,
}

#[derive(Default)]
struct State {
    seen: UdpSeen,
    oddities: VecDeque<Oddity>,
    connections: HashSet<u64>,
    peers: Vec<SocketAddr>,
}

pub struct UdpTracker {
    pub addr: SocketAddr,
    state: Arc<Mutex<State>>,
    serve: JoinHandle<()>,
}

impl UdpTracker {
    /// The first announces are answered in these odd ways, the others as they should be.
    pub async fn start(oddities: &[Oddity]) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").await.expect("bind a local port");
        let elsewhere = UdpSocket::bind("127.0.0.1:0").await.expect("bind a local port");
        let addr = socket.local_addr().expect("local address");
        let state = Arc::new(Mutex::new(State {
            oddities: oddities.iter().copied().collect(),
            ..State::default()
        }));
        let shared = Arc::clone(&state);
        let serve = tokio::spawn(async move {
            let mut buffer = vec![0; 4096];
            loop {
                let Ok((len, from)) = socket.recv_from(&mut buffer).await else {
                    continue;
                };
                let (answer, odd) = lock(&shared).answer(&buffer[..len]);
                let from_here = if odd { &elsewhere } else { &socket };
                if let Some(answer) = answer {
                    let _ = from_here.send_to(&answer, from).await;
                }
            }
        });
        Self { addr, state, serve }
    }

    pub fn url(&self) -> String {
        format!("udp://{}/announce", self.addr)
    }

    pub fn seen(&self) -> UdpSeen {
        lock(&self.state).seen.clone()
    }

    pub fn set_peers(&self, peers: Vec<SocketAddr>) {
        lock(&self.state).peers = peers;
    }

    /// Refuses the numbers given so far, as after a restart.
    pub fn forget_connections(&self) {
        lock(&self.state).connections.clear();
    }
}

impl Drop for UdpTracker {
    fn drop(&mut self) {
        self.serve.abort();
    }
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn numbers(numbers: &[u32]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_be_bytes()).collect()
}

impl State {
    /// The answer, if there is one, and whether it comes from elsewhere.
    fn answer(&mut self, packet: &[u8]) -> (Option<Vec<u8>>, bool) {
        let word = |at: usize| Some(u32::from_be_bytes(*packet.get(at..)?.first_chunk::<4>()?));
        let connection = packet.first_chunk::<8>().map_or(0, |b| u64::from_be_bytes(*b));
        let (Some(action), Some(transaction)) = (word(8), word(12)) else {
            return (None, false);
        };
        if action == 0 {
            self.seen.connects += 1;
            let given = 1000 + self.seen.connects as u64;
            self.connections.insert(given);
            let answer = [numbers(&[0, transaction]), given.to_be_bytes().to_vec()].concat();
            return (Some(answer), false);
        }
        let refusal = |why: &str| [numbers(&[3, transaction]), why.as_bytes().to_vec()].concat();
        if !self.connections.contains(&connection) {
            return (Some(refusal("connection unknown")), false);
        }
        if action == 2 {
            self.seen.scrapes += 1;
            let mut answer = numbers(&[2, transaction]);
            for key in packet.get(16..).unwrap_or_default().as_chunks::<20>().0 {
                answer.extend(numbers(&[12, u32::from(key[0]), 3]));
            }
            return (Some(answer), false);
        }
        self.seen.announces.push(packet.to_vec());
        let oddity = self.oddities.pop_front();
        let told = if oddity == Some(Oddity::WrongTransaction) {
            transaction.wrapping_add(1)
        } else {
            transaction
        };
        let mut answer = numbers(&[1, told, 1800, 3, 12]);
        for peer in &self.peers {
            if let IpAddr::V4(ip) = peer.ip() {
                answer.extend(ip.octets());
                answer.extend(peer.port().to_be_bytes());
            }
        }
        match oddity {
            Some(Oddity::Silent) => (None, false),
            Some(Oddity::Refuse) => (Some(refusal("not registered")), false),
            _ => (Some(answer), oddity == Some(Oddity::FromElsewhere)),
        }
    }
}
