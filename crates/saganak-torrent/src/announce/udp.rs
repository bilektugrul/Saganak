//! Trackers asked over UDP (BEP 15), with the rest of their address told as BEP 41 says.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use saganak_net::hold;
use tokio::net::UdpSocket;
use tokio::sync::oneshot;
use tokio::task::AbortHandle;
use tokio::time::Instant;

use super::Event;
use super::heard::cleaned;
use super::peers::compact;
use crate::scrape::ScrapeRow;
use crate::status::HashKey;

const MAGIC: u64 = 0x0417_2710_1980;
const CONNECT: u32 = 0;
const ANNOUNCE: u32 = 1;
const SCRAPE: u32 = 2;
const REFUSED: u32 = 3;
/// How long the number a tracker gives when connecting may be used.
const CONNECTED_FOR: Duration = Duration::from_secs(60);
const WAITS: [Duration; 2] = [Duration::from_secs(15), Duration::from_secs(30)];
const LONGEST_DATAGRAM: usize = 64 * 1024;
const LONGEST_OPTION: usize = 255;
const URL_DATA: u8 = 2;
const END_OF_OPTIONS: u8 = 0;
/// As many torrents as fit in one scrape.
const SCRAPED_TOGETHER: usize = 74;
const NO_ANSWER: &str = "no answer";
const UNREADABLE: &str = "unreadable answer";

#[derive(Clone, Debug)]
pub struct Announce {
    pub key: HashKey,
    pub peer_id: [u8; 20],
    pub downloaded: u64,
    pub left: u64,
    pub uploaded: u64,
    pub event: Event,
    /// Tells the tracker it is still us after our address changed.
    pub secret: u32,
    pub want: i32,
    pub port: u16,
    /// What follows the host, such as `/announce?passkey=1`.
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub interval: u32,
    pub leechers: u32,
    pub seeds: u32,
    pub peers: Vec<SocketAddr>,
}

type Open = Arc<Mutex<HashMap<u32, (SocketAddr, oneshot::Sender<Vec<u8>>)>>>;

struct Socket {
    socket: Arc<UdpSocket>,
    reader: AbortHandle,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// A request whose answer is waited for; forgotten when nobody waits any more.
struct Waiting<'a> {
    open: &'a Open,
    transaction: u32,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.remove(&self.transaction);
    }
}

pub struct Udp {
    device: Option<String>,
    waits: [Duration; 2],
    /// One for IPv4 and one for IPv6, opened when first needed.
    sockets: Mutex<[Option<Socket>; 2]>,
    open: Open,
    connections: Mutex<HashMap<SocketAddr, (u64, Instant)>>,
}

impl Udp {
    /// Its sockets are held to `device` if there is one.
    pub fn new(device: Option<String>) -> Self {
        Self::with_waits(device, WAITS)
    }

    fn with_waits(device: Option<String>, waits: [Duration; 2]) -> Self {
        Self {
            device,
            waits,
            sockets: Mutex::default(),
            open: Open::default(),
            connections: Mutex::default(),
        }
    }

    /// Has to be called on a runtime.
    ///
    /// # Errors
    /// Why it failed, in words that may be shown.
    pub async fn announce(&self, tracker: SocketAddr, what: &Announce) -> Result<Answer, String> {
        let answer = self.ask(tracker, ANNOUNCE, &announce_body(what)).await?;
        let (Some(interval), Some(leechers), Some(seeds)) = (word(&answer, 0), word(&answer, 1), word(&answer, 2))
        else {
            return Err(UNREADABLE.into());
        };
        Ok(Answer {
            interval,
            leechers,
            seeds,
            peers: compact(&answer[12..], tracker.is_ipv6()),
        })
    }

    /// How many share each of the torrents, in their order.
    ///
    /// # Errors
    /// As for [`Self::announce`].
    pub async fn scrape(&self, tracker: SocketAddr, keys: &[HashKey]) -> Result<Vec<(HashKey, ScrapeRow)>, String> {
        let mut out = Vec::new();
        for some in keys.chunks(SCRAPED_TOGETHER) {
            let answer = self.ask(tracker, SCRAPE, &some.concat()).await?;
            out.extend(some.iter().zip(answer.as_chunks::<12>().0).filter_map(|(key, row)| {
                let row = ScrapeRow {
                    complete: word(row, 0)?,
                    downloaded: word(row, 1)?,
                    incomplete: word(row, 2)?,
                };
                Some((*key, row))
            }));
        }
        Ok(out)
    }

    async fn ask(&self, tracker: SocketAddr, action: u32, body: &[u8]) -> Result<Vec<u8>, String> {
        let mut failure = NO_ANSWER.to_owned();
        for wait in self.waits {
            let known = self.connection(tracker);
            let asking = async {
                let connection = match known {
                    Some(connection) => connection,
                    None => self.connect(tracker).await?,
                };
                self.exchange(tracker, connection, action, body).await
            };
            match tokio::time::timeout(wait, asking).await {
                Ok(Ok(answer)) => return Ok(answer),
                // A tracker that started anew doesn't know the number it gave us before.
                Ok(Err(why)) if known.is_some() => failure = why,
                Ok(Err(why)) => return Err(why),
                Err(_) => NO_ANSWER.clone_into(&mut failure),
            }
            self.forget(tracker);
        }
        Err(failure)
    }

    fn connection(&self, tracker: SocketAddr) -> Option<u64> {
        let known = self.connections.lock().unwrap_or_else(PoisonError::into_inner);
        let (connection, since) = known.get(&tracker)?;
        (since.elapsed() < CONNECTED_FOR).then_some(*connection)
    }

    fn forget(&self, tracker: SocketAddr) {
        let mut known = self.connections.lock().unwrap_or_else(PoisonError::into_inner);
        known.remove(&tracker);
    }

    async fn connect(&self, tracker: SocketAddr) -> Result<u64, String> {
        let asked = Instant::now();
        let answer = self.exchange(tracker, MAGIC, CONNECT, &[]).await?;
        let connection = answer.first_chunk::<8>().ok_or(UNREADABLE)?;
        let connection = u64::from_be_bytes(*connection);
        let mut known = self.connections.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|_, (_, since)| since.elapsed() < CONNECTED_FOR);
        known.insert(tracker, (connection, asked));
        Ok(connection)
    }

    /// Sends one request and gives what follows the head of its answer.
    async fn exchange(
        &self,
        tracker: SocketAddr,
        connection: u64,
        action: u32,
        body: &[u8],
    ) -> Result<Vec<u8>, String> {
        let transaction = getrandom::u32().map_err(|e| e.to_string())?;
        let (tell, answer) = oneshot::channel();
        self.open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(transaction, (tracker, tell));
        let _waiting = Waiting {
            open: &self.open,
            transaction,
        };
        let mut packet = connection.to_be_bytes().to_vec();
        packet.extend_from_slice(&action.to_be_bytes());
        packet.extend_from_slice(&transaction.to_be_bytes());
        packet.extend_from_slice(body);
        let socket = self.socket(tracker.is_ipv6()).map_err(|e| e.to_string())?;
        if let Err(e) = socket.send_to(&packet, tracker).await {
            // Its device may have gone; the next request opens another one.
            self.close(tracker.is_ipv6());
            return Err(e.to_string());
        }
        let answer = answer.await.map_err(|_| NO_ANSWER)?;
        let rest = answer.get(8..).unwrap_or_default();
        match word(&answer, 0) {
            Some(said) if said == action => Ok(rest.to_vec()),
            Some(REFUSED) => Err(cleaned(&String::from_utf8_lossy(rest))),
            _ => Err(UNREADABLE.into()),
        }
    }

    fn close(&self, v6: bool) {
        self.sockets.lock().unwrap_or_else(PoisonError::into_inner)[usize::from(v6)] = None;
    }

    fn socket(&self, v6: bool) -> io::Result<Arc<UdpSocket>> {
        let mut sockets = self.sockets.lock().unwrap_or_else(PoisonError::into_inner);
        let place = &mut sockets[usize::from(v6)];
        if let Some(open) = place {
            return Ok(Arc::clone(&open.socket));
        }
        let socket = hold::open_udp(self.device.as_deref(), v6)?;
        socket.set_nonblocking(true)?;
        let socket = Arc::new(UdpSocket::from_std(socket)?);
        let reader = tokio::spawn(listen(Arc::clone(&socket), Arc::clone(&self.open))).abort_handle();
        *place = Some(Socket {
            socket: Arc::clone(&socket),
            reader,
        });
        Ok(socket)
    }
}

async fn listen(socket: Arc<UdpSocket>, open: Open) {
    let mut buffer = vec![0; LONGEST_DATAGRAM];
    loop {
        let (len, from) = match socket.recv_from(&mut buffer).await {
            Ok(got) => got,
            // Windows tells here that an earlier packet reached nobody.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let packet = &buffer[..len];
        let Some(transaction) = word(packet, 1) else { continue };
        let mut open = open.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = |(tracker, _): &(SocketAddr, _)| tracker.ip() == from.ip() && tracker.port() == from.port();
        if open.get(&transaction).is_some_and(asked)
            && let Some((_, tell)) = open.remove(&transaction)
        {
            let _ = tell.send(packet.to_vec());
        }
    }
}

/// The `at`th number of four bytes.
fn word(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at * 4..)?.first_chunk::<4>().map(|b| u32::from_be_bytes(*b))
}

fn announce_body(what: &Announce) -> Vec<u8> {
    let event: u32 = match what.event {
        Event::None => 0,
        Event::Completed => 1,
        Event::Started => 2,
        Event::Stopped => 3,
    };
    let mut out = Vec::with_capacity(128);
    out.extend_from_slice(&what.key);
    out.extend_from_slice(&what.peer_id);
    for count in [what.downloaded, what.left, what.uploaded] {
        out.extend_from_slice(&count.to_be_bytes());
    }
    out.extend_from_slice(&event.to_be_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&what.secret.to_be_bytes());
    out.extend_from_slice(&what.want.to_be_bytes());
    out.extend_from_slice(&what.port.to_be_bytes());
    for part in what.path.as_bytes().chunks(LONGEST_OPTION) {
        out.push(URL_DATA);
        out.push(u8::try_from(part.len()).unwrap_or(u8::MAX));
        out.extend_from_slice(part);
    }
    if !what.path.is_empty() {
        out.push(END_OF_OPTIONS);
    }
    out
}

#[cfg(test)]
mod tests {
    use saganak_testkit::swarm::{Oddity, UdpTracker};

    use super::*;

    const KEY: HashKey = [7; 20];
    const LONG: Duration = Duration::from_secs(20);

    fn announce(event: Event) -> Announce {
        Announce {
            key: KEY,
            peer_id: [b'p'; 20],
            downloaded: 1,
            left: 2,
            uploaded: 3,
            event,
            secret: 4,
            want: 200,
            port: 6881,
            path: format!("/announce?passkey={}", "x".repeat(300)),
        }
    }

    fn udp() -> Udp {
        Udp::with_waits(None, [LONG; 2])
    }

    #[tokio::test]
    async fn an_announce_says_everything_and_hears_the_peers() {
        let tracker = UdpTracker::start(&[]).await;
        tracker.set_peers(vec!["1.2.3.4:5".parse().unwrap(), "6.7.8.9:10".parse().unwrap()]);
        let udp = udp();
        let heard = udp.announce(tracker.addr, &announce(Event::Started)).await.unwrap();
        assert_eq!(
            heard,
            Answer {
                interval: 1800,
                leechers: 3,
                seeds: 12,
                peers: vec!["1.2.3.4:5".parse().unwrap(), "6.7.8.9:10".parse().unwrap()],
            }
        );
        udp.announce(tracker.addr, &announce(Event::Stopped)).await.unwrap();
        let seen = tracker.seen();
        assert_eq!(seen.connects, 1, "the number is used again");
        let asked = &seen.announces[0];
        assert_eq!(asked[16..36], KEY);
        assert_eq!(asked[36..56], [b'p'; 20]);
        assert_eq!(
            asked[56..80],
            [
                [0, 0, 0, 0, 0, 0, 0, 1],
                [0, 0, 0, 0, 0, 0, 0, 2],
                [0, 0, 0, 0, 0, 0, 0, 3]
            ]
            .concat()
        );
        assert_eq!(
            asked[80..98],
            [0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 200, 0x1a, 0xe1]
        );
        let path = announce(Event::None).path;
        assert_eq!(asked[98..100], [2, 255]);
        assert_eq!(asked[100..355], path.as_bytes()[..255]);
        assert_eq!(usize::from(asked[356]), path.len() - 255);
        assert_eq!(asked.last(), Some(&0));
        assert_eq!(seen.announces[1][80..84], [0, 0, 0, 3]);
    }

    #[tokio::test]
    async fn answers_that_are_not_ours_are_passed_over() {
        let second_try = |oddity| async move {
            let tracker = UdpTracker::start(&[oddity]).await;
            let udp = Udp::with_waits(None, [Duration::from_secs(1), LONG]);
            let heard = udp.announce(tracker.addr, &announce(Event::None)).await;
            heard.map(|a| a.seeds)
        };
        let heard = tokio::join!(
            second_try(Oddity::Silent),
            second_try(Oddity::FromElsewhere),
            second_try(Oddity::WrongTransaction)
        );
        assert_eq!(heard, (Ok(12), Ok(12), Ok(12)));
    }

    #[tokio::test]
    async fn a_refusal_is_told_in_its_words() {
        let tracker = UdpTracker::start(&[Oddity::Refuse]).await;
        let udp = udp();
        let said = udp.announce(tracker.addr, &announce(Event::None)).await;
        assert_eq!(said, Err("not registered".into()));
        let again = udp.announce(tracker.addr, &announce(Event::None)).await;
        assert!(again.is_ok(), "{again:?}");
    }

    #[tokio::test]
    async fn a_tracker_that_forgot_us_is_connected_to_again() {
        let tracker = UdpTracker::start(&[]).await;
        let udp = udp();
        udp.announce(tracker.addr, &announce(Event::None)).await.unwrap();
        tracker.forget_connections();
        udp.announce(tracker.addr, &announce(Event::None)).await.unwrap();
        assert_eq!(tracker.seen().connects, 2);
    }

    #[tokio::test]
    async fn nobody_there_is_no_answer() {
        let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let udp = Udp::with_waits(None, [Duration::from_millis(50); 2]);
        let said = udp.announce(silent.local_addr().unwrap(), &announce(Event::None)).await;
        assert_eq!(said, Err(NO_ANSWER.into()));
        assert!(udp.open.lock().unwrap().is_empty(), "nothing is waited for any more");
    }

    #[tokio::test]
    async fn counts_are_asked_for() {
        let tracker = UdpTracker::start(&[]).await;
        let keys: Vec<HashKey> = (0..80).map(|n| [n; 20]).collect();
        let rows = udp().scrape(tracker.addr, &keys).await.unwrap();
        assert_eq!(rows.len(), 80);
        let row = ScrapeRow {
            complete: 12,
            incomplete: 3,
            downloaded: 79,
        };
        assert_eq!(rows[79], ([79; 20], row));
    }
}
