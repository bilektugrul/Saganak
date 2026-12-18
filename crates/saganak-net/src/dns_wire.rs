//! DNS messages on the wire (RFC 1035), just enough to ask for a host's A or AAAA records.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub(crate) const TYPE_A: u16 = 1;
pub(crate) const TYPE_AAAA: u16 = 28;

/// A recursive query for `host`'s records of `kind`.
pub(crate) fn query(id: u16, host: &str, kind: u16) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(host.len() + 18);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in host.trim_end_matches('.').split('.') {
        let len = u8::try_from(label.len()).ok().filter(|l| (1..=63).contains(l))?;
        out.push(len);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    Some(out)
}

/// What a reply says: the addresses (with the smallest time to live), or that it was cut short and must be asked
/// again over TCP.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Reply {
    Addresses(Vec<IpAddr>, u32),
    Truncated,
}

/// Reads a reply to the query with `id`; `None` when it isn't one, or failed.
pub(crate) fn parse(id: u16, msg: &[u8]) -> Option<Reply> {
    let word = |at: usize| msg.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    if word(0)? != id || msg[2] & 0x80 == 0 {
        return None;
    }
    if msg[2] & 0x02 != 0 {
        return Some(Reply::Truncated);
    }
    if msg[3] & 0x0f != 0 {
        return Some(Reply::Addresses(Vec::new(), 0));
    }
    let (questions, answers) = (word(4)?, word(6)?);
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(msg, at)? + 4;
    }
    let mut ips = Vec::new();
    let mut ttl = u32::MAX;
    for _ in 0..answers {
        at = skip_name(msg, at)?;
        let kind = word(at)?;
        let life = msg
            .get(at + 4..at + 8)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))?;
        let len = usize::from(word(at + 8)?);
        let data = msg.get(at + 10..at + 10 + len)?;
        at += 10 + len;
        let ip = match (kind, len) {
            (TYPE_A, 4) => IpAddr::V4(Ipv4Addr::new(data[0], data[1], data[2], data[3])),
            (TYPE_AAAA, 16) => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(data).ok()?)),
            _ => continue,
        };
        ips.push(ip);
        ttl = ttl.min(life);
    }
    Some(Reply::Addresses(ips, if ttl == u32::MAX { 0 } else { ttl }))
}

fn skip_name(msg: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let len = *msg.get(at)?;
        match len {
            0 => return Some(at + 1),
            l if l & 0xc0 == 0xc0 => return Some(at + 2),
            l => at += 1 + usize::from(l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_queries_and_reads_replies() {
        let q = query(0x1234, "example.com", TYPE_A).unwrap_or_default();
        assert_eq!(&q[..4], &[0x12, 0x34, 0x01, 0x00]);
        assert_eq!(&q[12..25], b"\x07example\x03com\x00");
        assert_eq!(query(1, "bad..name", TYPE_A), None);

        let mut reply = q.clone();
        reply[2] = 0x81;
        reply[3] = 0x80;
        reply[7] = 2;
        for (kind, data, ttl) in [
            (TYPE_A, vec![93u8, 184, 215, 14], 300u32),
            (5, vec![0xc0, 0x0c], 9),
            (TYPE_A, vec![1, 2, 3, 4], 60),
        ] {
            reply.extend_from_slice(&[0xc0, 0x0c]);
            reply.extend_from_slice(&kind.to_be_bytes());
            reply.extend_from_slice(&[0, 1]);
            reply.extend_from_slice(&ttl.to_be_bytes());
            reply.extend_from_slice(&u16::try_from(data.len()).unwrap_or(0).to_be_bytes());
            reply.extend_from_slice(&data);
        }
        reply[7] = 3;
        let Some(Reply::Addresses(ips, ttl)) = parse(0x1234, &reply) else {
            panic!("a reply")
        };
        assert_eq!(ips, vec![IpAddr::from([93, 184, 215, 14]), IpAddr::from([1, 2, 3, 4])]);
        assert_eq!(ttl, 60);
        assert_eq!(parse(0x9999, &reply), None);
        reply[2] |= 0x02;
        assert_eq!(parse(0x1234, &reply), Some(Reply::Truncated));
    }
}
