//! The peers in a tracker's answer.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use saganak_domain::bencode::Value;

/// More than trackers give; an answer may not fill the memory.
const MOST: usize = 1000;
const V4: usize = 6;
const V6: usize = 18;

/// Peers written one after another, the address first and then the port.
pub(super) fn compact(bytes: &[u8], v6: bool) -> Vec<SocketAddr> {
    bytes
        .chunks_exact(if v6 { V6 } else { V4 })
        .filter_map(|peer| {
            let (ip, port) = peer.split_last_chunk::<2>()?;
            let ip: IpAddr = if v6 {
                Ipv6Addr::from(<[u8; 16]>::try_from(ip).ok()?).into()
            } else {
                Ipv4Addr::from(<[u8; 4]>::try_from(ip).ok()?).into()
            };
            Some(SocketAddr::new(ip, u16::from_be_bytes(*port)))
        })
        .filter(|peer| peer.port() != 0)
        .take(MOST)
        .collect()
}

fn listed(peer: &Value<'_>) -> Option<SocketAddr> {
    let ip = peer.get("ip")?.text()?.parse().ok()?;
    let port = u16::try_from(peer.get("port")?.int()?).ok()?;
    (port != 0).then(|| SocketAddr::new(ip, port))
}

/// The peers of an HTTP tracker's answer, in either of the forms trackers use.
pub(super) fn read(root: &Value<'_>) -> Vec<SocketAddr> {
    let mut out = match root.get("peers") {
        Some(Value::Bytes(bytes)) => compact(bytes, false),
        Some(Value::List(peers)) => peers.iter().filter_map(listed).collect(),
        _ => Vec::new(),
    };
    if let Some(bytes) = root.get("peers6").and_then(Value::bytes) {
        out.extend(compact(bytes, true));
    }
    out.truncate(MOST);
    out
}

#[cfg(test)]
mod tests {
    use saganak_domain::bencode::parse;

    use super::*;

    fn peers(answer: &[u8]) -> Vec<String> {
        let root = parse(answer, 8, 1000).unwrap();
        read(&root).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn both_forms_are_read() {
        assert_eq!(
            peers(b"d5:peers12:\x01\x02\x03\x04\x1a\xe1\x05\x06\x07\x08\x00\x00e"),
            ["1.2.3.4:6881"],
            "a port of zero is no peer"
        );
        assert_eq!(
            peers(b"d5:peersld2:ip7:1.2.3.44:porti6881eed2:ip4:host4:porti1eed2:ip3:::14:porti70000eeee"),
            ["1.2.3.4:6881"]
        );
        let mut six = b"d6:peers618:".to_vec();
        six.extend_from_slice(&"2606:4700::1".parse::<Ipv6Addr>().unwrap().octets());
        six.extend_from_slice(b"\x1a\xe1e");
        assert_eq!(peers(&six), ["[2606:4700::1]:6881"]);
        assert_eq!(peers(b"d5:peersi1ee").len(), 0);
    }

    #[test]
    fn a_long_answer_is_cut() {
        assert_eq!(compact(&[1; (MOST + 5) * V4 + 3], false).len(), MOST);
        assert_eq!(compact(&[1; V4 - 1], false).len(), 0);
    }
}
