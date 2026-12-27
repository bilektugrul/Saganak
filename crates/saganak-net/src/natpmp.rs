//! Asking the router to let a port through: PCP (RFC 6887) first, and NAT-PMP (RFC 6886) for routers that don't know
//! it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::time::{Instant, timeout_at};

/// Where routers listen for either.
pub const PORT: u16 = 5351;

/// How long each try waits for an answer.
const WAITS: [Duration; 4] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

const PCP: u8 = 2;
const PCP_MAP: u8 = 1;
const ANSWER: u8 = 0x80;
const PCP_HEADER: usize = 24;
const PCP_SIZE: usize = 60;
const NATPMP_SIZE: usize = 16;

/// A port to let through; the nonce is what a PCP router knows the owner by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortMapping {
    pub port: u16,
    pub udp: bool,
    pub nonce: [u8; 12],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Pcp,
    NatPmp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Granted {
    /// The port others reach, not always the one asked for.
    pub external: u16,
    pub lifetime: Duration,
    pub protocol: Protocol,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MapError {
    #[error("the router didn't answer")]
    NoAnswer,
    #[error("the router refused with code {0}")]
    Refused(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Granted {
        external: u16,
        lifetime: u32,
    },
    Refused(u16),
    /// The router speaks only NAT-PMP.
    OtherVersion,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn natpmp_request(m: &PortMapping, lifetime: u32) -> [u8; 12] {
    let mut out = [0; 12];
    out[1] = if m.udp { 1 } else { 2 };
    out[4..6].copy_from_slice(&m.port.to_be_bytes());
    out[6..8].copy_from_slice(&if lifetime == 0 { 0 } else { m.port }.to_be_bytes());
    out[8..].copy_from_slice(&lifetime.to_be_bytes());
    out
}

fn natpmp_answer(m: &PortMapping, bytes: &[u8]) -> Option<Answer> {
    let opcode = ANSWER | if m.udp { 1 } else { 2 };
    if bytes.first() != Some(&0) || bytes.get(1) != Some(&opcode) {
        return None;
    }
    let code = u16_at(bytes, 2)?;
    if code != 0 {
        return Some(Answer::Refused(code));
    }
    if bytes.len() < NATPMP_SIZE || u16_at(bytes, 8)? != m.port {
        return None;
    }
    Some(Answer::Granted {
        external: u16_at(bytes, 10)?,
        lifetime: u32_at(bytes, 12)?,
    })
}

fn wide(ip: IpAddr) -> [u8; 16] {
    match ip {
        IpAddr::V4(v4) => v4.to_ipv6_mapped().octets(),
        IpAddr::V6(v6) => v6.octets(),
    }
}

const fn protocol_number(udp: bool) -> u8 {
    if udp { 17 } else { 6 }
}

fn pcp_request(m: &PortMapping, lifetime: u32, own: IpAddr) -> [u8; PCP_SIZE] {
    let mut out = [0; PCP_SIZE];
    out[0] = PCP;
    out[1] = PCP_MAP;
    out[4..8].copy_from_slice(&lifetime.to_be_bytes());
    out[8..24].copy_from_slice(&wide(own));
    out[24..36].copy_from_slice(&m.nonce);
    out[36] = protocol_number(m.udp);
    out[40..42].copy_from_slice(&m.port.to_be_bytes());
    out[42..44].copy_from_slice(&m.port.to_be_bytes());
    let any = if own.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    };
    out[44..].copy_from_slice(&wide(any));
    out
}

fn pcp_answer(m: &PortMapping, bytes: &[u8]) -> Option<Answer> {
    if bytes.first() == Some(&0) && bytes.len() >= 4 {
        return Some(Answer::OtherVersion);
    }
    if bytes.len() < PCP_HEADER || bytes[0] != PCP || bytes[1] != ANSWER | PCP_MAP {
        return None;
    }
    match bytes[3] {
        0 => {}
        1 => return Some(Answer::OtherVersion),
        code => return Some(Answer::Refused(code.into())),
    }
    let body = bytes.get(PCP_HEADER..PCP_SIZE)?;
    if body[..12] != m.nonce || body[12] != protocol_number(m.udp) || u16_at(body, 16)? != m.port {
        return None;
    }
    Some(Answer::Granted {
        external: u16_at(body, 18)?,
        lifetime: u32_at(bytes, 4)?,
    })
}

async fn ask(socket: &UdpSocket, packet: &[u8], read: impl Fn(&[u8]) -> Option<Answer>) -> Option<Answer> {
    let mut buf = [0; 1100];
    for wait in WAITS {
        let until = Instant::now() + wait;
        if socket.send(packet).await.is_ok() {
            while let Ok(Ok(n)) = timeout_at(until, socket.recv(&mut buf)).await {
                if let Some(answer) = read(&buf[..n]) {
                    return Some(answer);
                }
            }
        }
        tokio::time::sleep_until(until).await;
    }
    None
}

/// A socket that only hears `router`.
async fn socket_to(router: SocketAddr) -> Result<UdpSocket, MapError> {
    let any: IpAddr = if router.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    };
    let socket = UdpSocket::bind((any, 0)).await.map_err(|_| MapError::NoAnswer)?;
    socket.connect(router).await.map_err(|_| MapError::NoAnswer)?;
    Ok(socket)
}

/// # Errors
/// The router knows neither protocol or doesn't want to.
pub async fn map(router: SocketAddr, m: &PortMapping, lifetime: Duration) -> Result<Granted, MapError> {
    let seconds = u32::try_from(lifetime.as_secs()).unwrap_or(u32::MAX);
    let socket = socket_to(router).await?;
    let own = socket.local_addr().map_err(|_| MapError::NoAnswer)?.ip();
    let granted = |external, lifetime: u32, protocol| {
        Ok(Granted {
            external,
            lifetime: Duration::from_secs(lifetime.into()),
            protocol,
        })
    };
    match ask(&socket, &pcp_request(m, seconds, own), |b| pcp_answer(m, b)).await {
        Some(Answer::Granted { external, lifetime }) => return granted(external, lifetime, Protocol::Pcp),
        Some(Answer::Refused(code)) => return Err(MapError::Refused(code)),
        Some(Answer::OtherVersion) | None => {}
    }
    match ask(&socket, &natpmp_request(m, seconds), |b| natpmp_answer(m, b)).await {
        Some(Answer::Granted { external, lifetime }) => granted(external, lifetime, Protocol::NatPmp),
        Some(Answer::Refused(code)) => Err(MapError::Refused(code)),
        Some(Answer::OtherVersion) | None => Err(MapError::NoAnswer),
    }
}

/// Closes the port again; an answer isn't waited for longer than one try.
pub async fn unmap(router: SocketAddr, m: &PortMapping, protocol: Protocol) {
    let Ok(socket) = socket_to(router).await else { return };
    let Ok(own) = socket.local_addr() else { return };
    let sent = match protocol {
        Protocol::Pcp => socket.send(&pcp_request(m, 0, own.ip())).await,
        Protocol::NatPmp => socket.send(&natpmp_request(m, 0)).await,
    };
    if sent.is_ok() {
        let _ = tokio::time::timeout(WAITS[0], socket.recv(&mut [0; PCP_SIZE])).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TCP: PortMapping = PortMapping {
        port: 0x1234,
        udp: false,
        nonce: [7; 12],
    };

    #[test]
    fn natpmp_packets() {
        assert_eq!(
            natpmp_request(&TCP, 7200),
            [0, 2, 0, 0, 0x12, 0x34, 0x12, 0x34, 0, 0, 0x1c, 0x20]
        );
        assert_eq!(natpmp_request(&TCP, 0), [0, 2, 0, 0, 0x12, 0x34, 0, 0, 0, 0, 0, 0]);
        let ok = [0, 130, 0, 0, 0, 0, 0, 9, 0x12, 0x34, 0x20, 0, 0, 0, 0, 60];
        let granted = Answer::Granted {
            external: 0x2000,
            lifetime: 60,
        };
        assert_eq!(natpmp_answer(&TCP, &ok), Some(granted));
        assert_eq!(natpmp_answer(&TCP, &[0, 130, 0, 2]), Some(Answer::Refused(2)));
        assert_eq!(natpmp_answer(&TCP, &ok[..15]), None);
        assert_eq!(natpmp_answer(&PortMapping { udp: true, ..TCP }, &ok), None);
        assert_eq!(natpmp_answer(&PortMapping { port: 9, ..TCP }, &ok), None);
    }

    #[test]
    fn pcp_packets() {
        let own: IpAddr = "192.168.1.7".parse().unwrap();
        let mut packet = pcp_request(&TCP, 7200, own);
        assert_eq!(packet[..8], [2, 1, 0, 0, 0, 0, 0x1c, 0x20]);
        assert_eq!(packet[18..24], [0xff, 0xff, 192, 168, 1, 7]);
        assert_eq!(packet[36], 6);
        packet[1] = 0x81;
        packet[42] = 0x20;
        let granted = Answer::Granted {
            external: 0x2034,
            lifetime: 7200,
        };
        assert_eq!(pcp_answer(&TCP, &packet), Some(granted));
        assert_eq!(pcp_answer(&PortMapping { nonce: [8; 12], ..TCP }, &packet), None);
        packet[3] = 1;
        assert_eq!(pcp_answer(&TCP, &packet), Some(Answer::OtherVersion));
        packet[3] = 8;
        assert_eq!(pcp_answer(&TCP, &packet), Some(Answer::Refused(8)));
        assert_eq!(pcp_answer(&TCP, &[0, 129, 0, 1]), Some(Answer::OtherVersion));
        assert_eq!(pcp_answer(&TCP, &[]), None);
    }

    /// Answers like a router that knows NAT-PMP only.
    async fn old_router() -> (SocketAddr, tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut buf = [0; 100];
            while let Ok((n, from)) = socket.recv_from(&mut buf).await {
                let asked = &buf[..n];
                let answer = if asked[0] == 0 {
                    let _ = tx.send(asked.to_vec());
                    let mut out = vec![0, 0x80 | asked[1], 0, 0, 0, 0, 0, 1];
                    out.extend([asked[4], asked[5], asked[6], asked[7], 0, 0, 0x0e, 0x10]);
                    out
                } else {
                    vec![0, 0x80 | asked[1], 0, 1, 0, 0, 0, 1]
                };
                let _ = socket.send_to(&answer, from).await;
            }
        });
        (addr, rx)
    }

    #[tokio::test]
    async fn an_old_router_is_asked_its_way() {
        let (router, mut asked) = old_router().await;
        let granted = map(router, &TCP, Duration::from_secs(7200)).await.unwrap();
        assert_eq!((granted.external, granted.protocol), (0x1234, Protocol::NatPmp));
        assert_eq!(granted.lifetime, Duration::from_secs(3600));
        unmap(router, &TCP, granted.protocol).await;
        assert_eq!(asked.recv().await.unwrap(), natpmp_request(&TCP, 7200));
        assert_eq!(asked.recv().await.unwrap(), natpmp_request(&TCP, 0));
    }
}
