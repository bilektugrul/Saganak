//! Telling public addresses from local, private and special ones, including IPv6 forms that carry an IPv4 address.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddrClass {
    Public,
    Loopback,
    Private,
    LinkLocal,
    /// Carrier-grade NAT (`100.64.0.0/10`).
    Cgnat,
    Multicast,
    Unspecified,
    Documentation,
    Reserved,
}

/// The IPv4 address inside a mapped (`::ffff:a.b.c.d`), NAT64 (`64:ff9b::/96`) or 6to4 (`2002::/16`) address.
pub fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let o = ip.octets();
    if (s[..5] == [0; 5] && s[5] == 0xffff) || s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return Some(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
    }
    (s[0] == 0x2002).then(|| Ipv4Addr::new(o[2], o[3], o[4], o[5]))
}

pub fn classify(ip: IpAddr) -> AddrClass {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => embedded_v4(v6).map_or_else(|| classify_v6(v6), classify_v4),
    }
}

pub fn is_public(ip: IpAddr) -> bool {
    classify(ip) == AddrClass::Public
}

fn classify_v4(ip: Ipv4Addr) -> AddrClass {
    let n = u32::from(ip);
    V4_RANGES
        .iter()
        .find(|(start, end, _)| (u32::from(*start)..=u32::from(*end)).contains(&n))
        .map_or(AddrClass::Public, |(_, _, class)| *class)
}

fn classify_v6(ip: Ipv6Addr) -> AddrClass {
    let n = u128::from(ip);
    V6_RANGES
        .iter()
        .find(|(start, end, _)| (u128::from(*start)..=u128::from(*end)).contains(&n))
        .map_or(AddrClass::Public, |(_, _, class)| *class)
}

const fn v4(a: u8, b: u8, c: u8, d: u8) -> Ipv4Addr {
    Ipv4Addr::new(a, b, c, d)
}

const V4_RANGES: &[(Ipv4Addr, Ipv4Addr, AddrClass)] = &[
    (v4(0, 0, 0, 0), v4(0, 0, 0, 0), AddrClass::Unspecified),
    (v4(0, 0, 0, 1), v4(0, 255, 255, 255), AddrClass::Reserved),
    (v4(10, 0, 0, 0), v4(10, 255, 255, 255), AddrClass::Private),
    (v4(100, 64, 0, 0), v4(100, 127, 255, 255), AddrClass::Cgnat),
    (v4(127, 0, 0, 0), v4(127, 255, 255, 255), AddrClass::Loopback),
    (v4(169, 254, 0, 0), v4(169, 254, 255, 255), AddrClass::LinkLocal),
    (v4(172, 16, 0, 0), v4(172, 31, 255, 255), AddrClass::Private),
    (v4(192, 0, 0, 0), v4(192, 0, 0, 255), AddrClass::Reserved),
    (v4(192, 0, 2, 0), v4(192, 0, 2, 255), AddrClass::Documentation),
    (v4(192, 168, 0, 0), v4(192, 168, 255, 255), AddrClass::Private),
    (v4(198, 18, 0, 0), v4(198, 19, 255, 255), AddrClass::Reserved),
    (v4(198, 51, 100, 0), v4(198, 51, 100, 255), AddrClass::Documentation),
    (v4(203, 0, 113, 0), v4(203, 0, 113, 255), AddrClass::Documentation),
    (v4(224, 0, 0, 0), v4(239, 255, 255, 255), AddrClass::Multicast),
    (v4(240, 0, 0, 0), v4(255, 255, 255, 255), AddrClass::Reserved),
];

const MAX: u16 = 0xffff;

const V6_RANGES: &[(Ipv6Addr, Ipv6Addr, AddrClass)] = &[
    (Ipv6Addr::UNSPECIFIED, Ipv6Addr::UNSPECIFIED, AddrClass::Unspecified),
    (Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, AddrClass::Loopback),
    (
        Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 0),
        Ipv6Addr::new(0x100, 0, 0, 0, MAX, MAX, MAX, MAX),
        AddrClass::Reserved,
    ),
    (
        Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0),
        Ipv6Addr::new(0x2001, 0xdb8, MAX, MAX, MAX, MAX, MAX, MAX),
        AddrClass::Documentation,
    ),
    (
        Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0),
        Ipv6Addr::new(0xfdff, MAX, MAX, MAX, MAX, MAX, MAX, MAX),
        AddrClass::Private,
    ),
    (
        Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0),
        Ipv6Addr::new(0xfebf, MAX, MAX, MAX, MAX, MAX, MAX, MAX),
        AddrClass::LinkLocal,
    ),
    (
        Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 0),
        Ipv6Addr::new(MAX, MAX, MAX, MAX, MAX, MAX, MAX, MAX),
        AddrClass::Multicast,
    ),
];

/// Names that only mean something on the local network.
pub fn is_local_host_name(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "localhost"
        || [".localhost", ".local", ".lan", ".home.arpa", ".internal"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
}

/// Every range that isn't public, as inclusive start and end: IPv4, the IPv6 forms that carry those IPv4 ranges, and
/// IPv6's own local ranges.
pub fn local_ranges() -> Vec<(IpAddr, IpAddr)> {
    let mut out = Vec::with_capacity(V4_RANGES.len() * 4 + V6_RANGES.len());
    for (start, end, _) in V4_RANGES {
        out.push((IpAddr::V4(*start), IpAddr::V4(*end)));
        for wrap in [mapped, nat64, six_to_four] {
            out.push((IpAddr::V6(wrap(*start, false)), IpAddr::V6(wrap(*end, true))));
        }
    }
    for (start, end, _) in V6_RANGES {
        out.push((IpAddr::V6(*start), IpAddr::V6(*end)));
    }
    out
}

fn halves(ip: Ipv4Addr) -> (u16, u16) {
    let o = ip.octets();
    (u16::from_be_bytes([o[0], o[1]]), u16::from_be_bytes([o[2], o[3]]))
}

fn mapped(ip: Ipv4Addr, _end: bool) -> Ipv6Addr {
    let (a, b) = halves(ip);
    Ipv6Addr::new(0, 0, 0, 0, 0, MAX, a, b)
}

fn nat64(ip: Ipv4Addr, _end: bool) -> Ipv6Addr {
    let (a, b) = halves(ip);
    Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, a, b)
}

fn six_to_four(ip: Ipv4Addr, end: bool) -> Ipv6Addr {
    let (a, b) = halves(ip);
    let fill = if end { MAX } else { 0 };
    Ipv6Addr::new(0x2002, a, b, fill, fill, fill, fill, fill)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(text: &str) -> AddrClass {
        classify(text.parse().expect("an address"))
    }

    #[test]
    fn ranges_from_first_to_last_address() {
        let table = [
            ("8.8.8.8", AddrClass::Public),
            ("1.1.1.1", AddrClass::Public),
            ("0.0.0.0", AddrClass::Unspecified),
            ("10.0.0.0", AddrClass::Private),
            ("10.255.255.255", AddrClass::Private),
            ("172.16.0.0", AddrClass::Private),
            ("172.31.255.255", AddrClass::Private),
            ("172.32.0.0", AddrClass::Public),
            ("192.168.0.0", AddrClass::Private),
            ("192.168.255.255", AddrClass::Private),
            ("100.64.0.0", AddrClass::Cgnat),
            ("100.127.255.255", AddrClass::Cgnat),
            ("100.128.0.0", AddrClass::Public),
            ("127.0.0.1", AddrClass::Loopback),
            ("169.254.1.1", AddrClass::LinkLocal),
            ("198.18.0.0", AddrClass::Reserved),
            ("198.19.255.255", AddrClass::Reserved),
            ("192.0.2.5", AddrClass::Documentation),
            ("203.0.113.9", AddrClass::Documentation),
            ("224.0.0.1", AddrClass::Multicast),
            ("255.255.255.255", AddrClass::Reserved),
            ("::", AddrClass::Unspecified),
            ("::1", AddrClass::Loopback),
            ("fc00::", AddrClass::Private),
            ("fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff", AddrClass::Private),
            ("fe80::1", AddrClass::LinkLocal),
            ("ff02::1", AddrClass::Multicast),
            ("2001:db8::1", AddrClass::Documentation),
            ("2001::1", AddrClass::Public),
            ("2606:4700::1111", AddrClass::Public),
            ("::ffff:192.168.1.1", AddrClass::Private),
            ("::ffff:8.8.8.8", AddrClass::Public),
            ("64:ff9b::a00:1", AddrClass::Private),
            ("2002:c0a8:0101::", AddrClass::Private),
            ("2002:0808:0808::1", AddrClass::Public),
        ];
        for (text, expected) in table {
            assert_eq!(class(text), expected, "{text}");
        }
    }

    #[test]
    fn mapped_forms_of_private_addresses_are_never_public() {
        let mut seed: u32 = 0x9e37_79b9;
        let privates: [(u8, u32); 5] = [(10, 8), (172, 12), (192, 16), (100, 10), (127, 8)];
        for _ in 0..2000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let (first, bits) = privates[seed as usize % privates.len()];
            let base: u32 = match first {
                172 => 0xac10_0000,
                192 => 0xc0a8_0000,
                100 => 0x6440_0000,
                f => u32::from(f) << 24,
            };
            let ip = Ipv4Addr::from(base | (seed >> bits));
            assert!(!is_public(IpAddr::V4(ip)), "{ip}");
            for wrap in [mapped, nat64, six_to_four] {
                let v6 = wrap(ip, false);
                assert!(!is_public(IpAddr::V6(v6)), "{v6}");
            }
        }
    }

    #[test]
    fn local_ranges_cover_every_non_public_class() {
        let ranges = local_ranges();
        let inside = |ip: IpAddr| ranges.iter().any(|(s, e)| *s <= ip && ip <= *e);
        for text in [
            "10.1.2.3",
            "::ffff:10.1.2.3",
            "64:ff9b::a01:203",
            "2002:a01:203::9",
            "fe80::7",
            "fd00::1",
        ] {
            assert!(inside(text.parse().expect("an address")), "{text}");
        }
        for text in ["8.8.8.8", "::ffff:8.8.8.8", "2606:4700::1111"] {
            assert!(!inside(text.parse().expect("an address")), "{text}");
        }
    }

    #[test]
    fn local_host_names() {
        for host in [
            "localhost",
            "printer.local",
            "nas.lan",
            "box.home.arpa",
            "svc.internal",
            "a.localhost.",
        ] {
            assert!(is_local_host_name(host), "{host}");
        }
        for host in ["example.com", "local.example.com", "lan.org"] {
            assert!(!is_local_host_name(host), "{host}");
        }
    }
}
