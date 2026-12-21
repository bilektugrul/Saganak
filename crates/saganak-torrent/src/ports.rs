//! Choosing the listening port.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, UdpSocket};
use std::ops::RangeInclusive;

const RANGE: RangeInclusive<u16> = 20_000..=60_000;
/// Well-known `BitTorrent` ports that networks throttle or block.
const CLASSIC: RangeInclusive<u16> = 6_881..=6_889;

/// TCP and UDP are both free on the port.
pub fn port_free(port: u16, ipv4_only: bool) -> bool {
    let v4 = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
    let v4_free = TcpListener::bind(v4).is_ok() && UdpSocket::bind(v4).is_ok();
    if ipv4_only || !v4_free {
        return v4_free;
    }
    let v6 = SocketAddr::from((Ipv6Addr::UNSPECIFIED, port));
    (TcpListener::bind(v6).is_ok() && UdpSocket::bind(v6).is_ok())
        || TcpListener::bind(v6).is_err_and(|e| e.kind() == io::ErrorKind::AddrNotAvailable)
}

/// A random free port in 20000–60000, never a classic `BitTorrent` one nor one in `avoid`.
pub fn pick_port(avoid: &[RangeInclusive<u16>]) -> io::Result<u16> {
    let span = u32::from(RANGE.end() - RANGE.start()) + 1;
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.subsec_nanos() | 1)
        ^ std::process::id();
    for _ in 0..200 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let port = RANGE.start() + u16::try_from(seed % span).unwrap_or(0);
        if CLASSIC.contains(&port) || avoid.iter().any(|r| r.contains(&port)) {
            continue;
        }
        if port_free(port, false) {
            return Ok(port);
        }
    }
    Err(io::Error::new(io::ErrorKind::AddrInUse, "no free port"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picked_ports_are_in_range_and_free() {
        for _ in 0..20 {
            let port = pick_port(&[30_000..=40_000, 50_000..=50_010]).unwrap();
            assert!(RANGE.contains(&port) && !CLASSIC.contains(&port) && !(30_000..=40_000).contains(&port));
        }
    }

    #[test]
    fn a_taken_port_is_not_free() {
        let held = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        assert!(!port_free(port, true));
    }
}
