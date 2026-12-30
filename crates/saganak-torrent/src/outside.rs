//! Our addresses as public servers of the DHT see them, for when no tracker tells them.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::net::{UdpSocket, lookup_host};

use crate::bencode;

/// Known to tell the address in their answers.
const SERVERS: [&str; 2] = ["dht.libtorrent.org:25401", "router.bittorrent.com:6881"];
const WAIT: Duration = Duration::from_secs(4);
const CALL: &[u8] = b"sg";

fn ping(id: &[u8; 20]) -> Vec<u8> {
    [&b"d1:ad2:id20:"[..], id, b"e1:q4:ping1:t2:", CALL, b"1:y1:qe"].concat()
}

/// The address in an answer to `ping`; a port follows it.
fn seen_as(answer: &[u8]) -> Option<IpAddr> {
    let root = bencode::parse(answer, 4, 100).ok()?;
    if root.get("t")?.bytes()? != CALL {
        return None;
    }
    let (host, _port) = root.get("ip")?.bytes()?.split_last_chunk::<2>()?;
    let v4 = <[u8; 4]>::try_from(host).map(IpAddr::from);
    v4.or_else(|_| <[u8; 16]>::try_from(host).map(IpAddr::from)).ok()
}

async fn ask(server: SocketAddr) -> Option<IpAddr> {
    let any: IpAddr = if server.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    };
    let mut id = [0; 20];
    getrandom::fill(&mut id).ok()?;
    let socket = UdpSocket::bind((any, 0)).await.ok()?;
    socket.connect(server).await.ok()?;
    socket.send(&ping(&id)).await.ok()?;
    let mut answer = [0; 1500];
    let size = tokio::time::timeout(WAIT, socket.recv(&mut answer)).await.ok()?.ok()?;
    seen_as(&answer[..size])
}

async fn of_kind(v6: bool) -> Option<IpAddr> {
    for name in SERVERS {
        let Ok(mut found) = lookup_host(name).await else {
            continue;
        };
        if let Some(server) = found.find(|a| a.is_ipv6() == v6)
            && let Some(ip) = ask(server).await
        {
            return Some(ip);
        }
    }
    None
}

/// Our address of each kind, as far as a server answers.
pub async fn addresses(ipv6: bool) -> Vec<IpAddr> {
    let six = async { if ipv6 { of_kind(true).await } else { None } };
    let (four, six) = tokio::join!(of_kind(false), six);
    four.into_iter().chain(six).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_read_from_an_answer() {
        let four = b"d2:ip6:\x05\x06\x07\x08\x1a\xe11:rd2:id20:aaaaaaaaaaaaaaaaaaaae1:t2:sg1:y1:re";
        assert_eq!(seen_as(four), Some("5.6.7.8".parse().unwrap()));
        let six = b"d2:ip18:\x20\x01\x0d\xb8\0\0\0\0\0\0\0\0\0\0\0\x01\x1a\xe11:t2:sg1:y1:re";
        assert_eq!(seen_as(six), Some("2001:db8::1".parse().unwrap()));
        assert_eq!(
            seen_as(b"d2:ip6:\x05\x06\x07\x08\x1a\xe11:t2:zz1:y1:re"),
            None,
            "to another call"
        );
        assert_eq!(seen_as(b"d1:t2:sg1:y1:re"), None, "not told");
        assert_eq!(seen_as(b"d2:ip3:abc1:t2:sg1:y1:re"), None);
        assert_eq!(seen_as(b"nonsense"), None);
    }

    #[tokio::test]
    async fn a_server_is_asked_with_a_ping() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = server.local_addr().unwrap();
        let answering = tokio::spawn(async move {
            let mut asked = [0; 1500];
            let (size, from) = server.recv_from(&mut asked).await.unwrap();
            let answer = b"d2:ip6:\x05\x06\x07\x08\x1a\xe11:t2:sg1:y1:re";
            server.send_to(answer, from).await.unwrap();
            asked[..size].to_vec()
        });
        assert_eq!(ask(addr).await, Some("5.6.7.8".parse().unwrap()));
        let asked = answering.await.unwrap();
        let root = bencode::parse(&asked, 4, 100).unwrap();
        assert_eq!(root.get("q").and_then(bencode::Value::text).as_deref(), Some("ping"));
        let id = root.get("a").and_then(|a| a.get("id")).and_then(bencode::Value::bytes);
        assert_eq!(id.map(<[u8]>::len), Some(20));
    }
}
