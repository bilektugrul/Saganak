//! The addresses peers may not come from, written in the P2P format the engine reads when a session starts.

use std::io::{self, Write as _};
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

/// What an empty list is written as: the engine can't read an empty file, and no peer has address 0.0.0.0.
pub const EMPTY: &str = "blocked:0.0.0.0-0.0.0.0\n";

/// Sorted, merged and inclusive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ranges {
    v4: Vec<(u32, u32)>,
    v6: Vec<(u128, u128)>,
}

impl Ranges {
    pub const fn is_empty(&self) -> bool {
        self.v4.is_empty() && self.v6.is_empty()
    }

    pub const fn len(&self) -> usize {
        self.v4.len() + self.v6.len()
    }

    #[cfg(feature = "libtorrent")]
    pub(crate) fn each(&self) -> impl Iterator<Item = (IpAddr, IpAddr)> {
        let v4 = self.v4.iter().map(|(s, e)| {
            let of = |bits| IpAddr::V4(Ipv4Addr::from_bits(bits));
            (of(*s), of(*e))
        });
        let v6 = self.v6.iter().map(|(s, e)| {
            let of = |bits| IpAddr::V6(std::net::Ipv6Addr::from_bits(bits));
            (of(*s), of(*e))
        });
        v4.chain(v6)
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(a) => inside(&self.v4, a.to_bits()),
            IpAddr::V6(a) => inside(&self.v6, a.to_bits()),
        }
    }

    pub(crate) fn add(&mut self, start: IpAddr, end: IpAddr) {
        match (start, end) {
            (IpAddr::V4(s), IpAddr::V4(e)) => self.v4.push((s.to_bits(), e.to_bits())),
            (IpAddr::V6(s), IpAddr::V6(e)) => self.v6.push((s.to_bits(), e.to_bits())),
            _ => {}
        }
    }

    /// Every IPv4 range in its IPv6 form too, which a peer list can name an IPv4 peer by.
    fn add_mapped(&mut self) {
        let mapped = |bits: u32| Ipv4Addr::from_bits(bits).to_ipv6_mapped().to_bits();
        self.v6.extend(self.v4.iter().map(|(s, e)| (mapped(*s), mapped(*e))));
    }

    /// Everything in either.
    #[must_use]
    pub fn joined(mut self, other: &Self) -> Self {
        self.v4.extend_from_slice(&other.v4);
        self.v6.extend_from_slice(&other.v6);
        self.merge();
        self
    }

    pub(crate) fn merge(&mut self) {
        merge(&mut self.v4);
        merge(&mut self.v6);
    }
}

fn inside<T: Ord + Copy>(ranges: &[(T, T)], value: T) -> bool {
    let i = ranges.partition_point(|(start, _)| *start <= value);
    i > 0 && ranges[i - 1].1 >= value
}

fn merge<T: Ord + Copy + Into<u128>>(ranges: &mut Vec<(T, T)>) {
    ranges.retain(|(s, e)| s <= e);
    ranges.sort_unstable();
    let mut out: Vec<(T, T)> = Vec::with_capacity(ranges.len());
    for &(start, end) in ranges.iter() {
        match out.last_mut() {
            Some(last) if start.into() <= last.1.into().saturating_add(1) => {
                if end > last.1 {
                    last.1 = end;
                }
            }
            _ => out.push((start, end)),
        }
    }
    *ranges = out;
}

/// `local` blocks local and private addresses, in every form IPv6 can carry an IPv4 address.
pub fn build(local: bool, banned: &[IpAddr], user: Option<&Ranges>) -> Ranges {
    let mut out = user.cloned().unwrap_or_default();
    for ip in banned {
        out.add(*ip, *ip);
    }
    out.add_mapped();
    if local {
        for (start, end) in saganak_net::addr::local_ranges() {
            out.add(start, end);
        }
    }
    out.merge();
    out
}

pub fn to_p2p(r: &Ranges) -> String {
    use std::fmt::Write as _;
    use std::net::Ipv6Addr;
    if r.is_empty() {
        return EMPTY.to_owned();
    }
    let mut out = String::with_capacity((r.v4.len() + r.v6.len()) * 40);
    for (s, e) in &r.v4 {
        let _ = writeln!(out, "blocked:{}-{}", Ipv4Addr::from_bits(*s), Ipv4Addr::from_bits(*e));
    }
    for (s, e) in &r.v6 {
        let _ = writeln!(out, "blocked:{}-{}", Ipv6Addr::from_bits(*s), Ipv6Addr::from_bits(*e));
    }
    out
}

/// Written beside the target and renamed over it, so the engine never reads half a list.
pub fn write(path: &Path, r: &Ranges) -> io::Result<()> {
    let temp = path.with_extension("tmp");
    {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(to_p2p(r).as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use std::net::Ipv6Addr;

    use super::*;

    #[test]
    fn local_ranges_cover_every_form() {
        let r = build(true, &[], None);
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.0.5",
            "64:ff9b::a00:1",
            "2002:c0a8:101::1",
            "fe80::1",
            "fd00::1",
        ] {
            assert!(r.contains(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(!r.contains(ip.parse().unwrap()), "{ip}");
        }
        assert!(!build(false, &[], None).contains(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    }

    #[test]
    fn banned_and_user_ranges_merge() {
        let mut user = Ranges::default();
        user.add("1.0.0.0".parse().unwrap(), "1.0.0.10".parse().unwrap());
        user.add("1.0.0.11".parse().unwrap(), "1.0.0.20".parse().unwrap());
        user.add("1.0.0.5".parse().unwrap(), "1.0.0.6".parse().unwrap());
        let banned = [IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9)), IpAddr::V6(Ipv6Addr::LOCALHOST)];
        let r = build(false, &banned, Some(&user));
        assert_eq!(r.v4.len(), 2);
        assert_eq!(r.v6.len(), 3);
        assert!(r.contains("::ffff:1.0.0.15".parse().unwrap()) && r.contains("::ffff:9.9.9.9".parse().unwrap()));
        assert!(r.contains("1.0.0.15".parse().unwrap()));
        assert!(!r.contains("1.0.0.21".parse().unwrap()));
        assert!(r.contains("9.9.9.9".parse().unwrap()));
        let text = to_p2p(&r);
        assert_eq!(text.lines().next(), Some("blocked:1.0.0.0-1.0.0.20"));
        assert!(text.contains("blocked:::1-::1"));
    }

    #[test]
    fn written_atomically() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("blocklist.p2p");
        write(&path, &build(true, &[], None)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.lines().count() > 20);
        assert!(!path.with_extension("tmp").exists());
    }
}
