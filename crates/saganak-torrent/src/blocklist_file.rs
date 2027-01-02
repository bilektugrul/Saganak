//! Reading IP block lists people download: `PeerGuardian` text (P2P) and binary (P2B), eMule's DAT, and plain
//! addresses or networks. What a list is shows in its bytes, not its name.

use std::io::Read as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use crate::blocklist::Ranges;

/// A list may not be larger, packed or unpacked.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;

/// eMule blocks a range whose access level is below this.
const DAT_ALLOWED: u32 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ListError {
    #[error("the list is too large")]
    TooLarge,
    #[error("the archive can't be read")]
    Archive,
    #[error("no addresses were found in it")]
    Empty,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParseReport {
    /// Lines or entries that couldn't be read.
    pub bad: usize,
}

/// # Errors
/// It is too large, a broken archive, or has no addresses.
pub fn parse(bytes: &[u8]) -> Result<(Ranges, ParseReport), ListError> {
    if bytes.len() > MAX_BYTES {
        return Err(ListError::TooLarge);
    }
    let unpacked;
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        unpacked = unpack(flate2::read::MultiGzDecoder::new(bytes))?;
        &unpacked[..]
    } else if bytes.starts_with(b"PK\x03\x04") {
        unpacked = unzip(bytes)?;
        &unpacked[..]
    } else {
        bytes
    };
    let mut ranges = Ranges::default();
    let bad = match bytes.strip_prefix(b"\xff\xff\xff\xff\xff\xff\xff\xffP2B") {
        Some(rest) => read_p2b(rest, &mut ranges),
        None => read_text(&String::from_utf8_lossy(bytes), &mut ranges),
    };
    ranges.merge();
    if ranges.is_empty() {
        return Err(ListError::Empty);
    }
    Ok((ranges, ParseReport { bad }))
}

/// Writes the ranges so that `parse` reads them; the file is never half written.
///
/// # Errors
/// The file couldn't be written.
pub fn write(path: &Path, ranges: &Ranges) -> std::io::Result<()> {
    use std::fmt::Write as _;
    use std::io::Write as _;

    let mut text = String::with_capacity(ranges.len() * 40);
    for (first, last) in ranges.each() {
        let _ = writeln!(text, "blocked:{first}-{last}");
    }
    let temp = path.with_extension("tmp");
    let mut file = std::fs::File::create(&temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temp, path)
}

fn unpack(reader: impl std::io::Read) -> Result<Vec<u8>, ListError> {
    let mut out = Vec::new();
    reader
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| ListError::Archive)?;
    if out.len() > MAX_BYTES {
        return Err(ListError::TooLarge);
    }
    Ok(out)
}

fn le(bytes: &[u8], at: usize, len: usize) -> Option<usize> {
    let part = bytes.get(at..at.checked_add(len)?)?;
    part.iter()
        .rev()
        .try_fold(0usize, |n, b| n.checked_mul(256)?.checked_add(usize::from(*b)))
}

/// The only file of a ZIP archive, found through its central directory.
fn unzip(bytes: &[u8]) -> Result<Vec<u8>, ListError> {
    let entry = || {
        let from = bytes.len().saturating_sub(22 + usize::from(u16::MAX));
        let end = from + bytes[from..].windows(4).rposition(|w| w == b"PK\x05\x06")?;
        let mut at = le(bytes, end + 16, 4)?;
        let mut only = None;
        for _ in 0..le(bytes, end + 10, 2)? {
            if bytes.get(at..at + 4)? != b"PK\x01\x02" {
                return None;
            }
            let (name, extra, comment) = (le(bytes, at + 28, 2)?, le(bytes, at + 30, 2)?, le(bytes, at + 32, 2)?);
            if bytes.get(at + 46..at + 46 + name)?.last() != Some(&b'/') {
                if only.is_some() {
                    return None;
                }
                only = Some((le(bytes, at + 10, 2)?, le(bytes, at + 20, 4)?, le(bytes, at + 42, 4)?));
            }
            at += 46 + name + extra + comment;
        }
        let (method, packed, local) = only?;
        let start = local + 30 + le(bytes, local + 26, 2)? + le(bytes, local + 28, 2)?;
        Some((method, bytes.get(start..start.checked_add(packed)?)?))
    };
    match entry().ok_or(ListError::Archive)? {
        (0, data) => Ok(data.to_vec()),
        (8, data) => unpack(flate2::read::DeflateDecoder::new(data)),
        _ => Err(ListError::Archive),
    }
}

fn read_text(text: &str, ranges: &mut Ranges) -> usize {
    let mut bad = 0;
    for line in text.lines() {
        let line = line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if line.is_empty() || line.starts_with(['#', ';']) || line.starts_with("//") {
            continue;
        }
        match line_range(line) {
            Line::Blocked(start, end) if start.is_ipv4() == end.is_ipv4() && start <= end => ranges.add(start, end),
            Line::Allowed => {}
            Line::Blocked(..) | Line::Bad => bad += 1,
        }
    }
    bad
}

enum Line {
    Blocked(IpAddr, IpAddr),
    /// Listed only to be let through, as DAT files do.
    Allowed,
    Bad,
}

fn line_range(line: &str) -> Line {
    let found = |pair: Option<(IpAddr, IpAddr)>| pair.map_or(Line::Bad, |(s, e)| Line::Blocked(s, e));
    let mut fields = line.split(',').map(str::trim);
    let first = fields.next().unwrap_or_default();
    if let Some(pair) = span(first) {
        let allowed = fields
            .next()
            .and_then(|level| level.parse::<u32>().ok())
            .is_some_and(|level| level >= DAT_ALLOWED);
        return if allowed { Line::Allowed } else { found(Some(pair)) };
    }
    if let Some(pair) = network(line) {
        return found(Some(pair));
    }
    // P2P lines start with a name, which can hold colons and dashes itself.
    found(line.match_indices(':').find_map(|(i, _)| span(&line[i + 1..])))
}

fn span(text: &str) -> Option<(IpAddr, IpAddr)> {
    let (start, end) = text.split_once('-')?;
    Some((address(start)?, address(end)?))
}

fn network(text: &str) -> Option<(IpAddr, IpAddr)> {
    let Some((ip, bits)) = text.split_once('/') else {
        return address(text).map(|ip| (ip, ip));
    };
    let bits: u32 = bits.trim().parse().ok()?;
    match address(ip)? {
        IpAddr::V4(ip) => {
            let host = u32::MAX.checked_shr(bits).unwrap_or(0);
            let start = ip.to_bits() & !host;
            (bits <= 32).then(|| (Ipv4Addr::from(start).into(), Ipv4Addr::from(start | host).into()))
        }
        IpAddr::V6(ip) => {
            let host = u128::MAX.checked_shr(bits).unwrap_or(0);
            let start = ip.to_bits() & !host;
            (bits <= 128).then(|| (Ipv6Addr::from(start).into(), Ipv6Addr::from(start | host).into()))
        }
    }
}

/// Lists pad IPv4 numbers with zeros, which the standard parser refuses.
fn address(text: &str) -> Option<IpAddr> {
    let text = text.trim();
    if text.contains(':') {
        return text.parse().ok();
    }
    let mut parts = text.split('.');
    let mut octets = [0; 4];
    for octet in &mut octets {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *octet = part.parse().ok()?;
    }
    parts.next().is_none().then(|| Ipv4Addr::from(octets).into())
}

struct Binary<'a>(&'a [u8]);

impl Binary<'_> {
    fn skip_name(&mut self) -> Option<()> {
        let end = self.0.iter().position(|b| *b == 0)?;
        self.0 = &self.0[end + 1..];
        Some(())
    }

    fn number(&mut self) -> Option<u32> {
        let (head, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_be_bytes(*head))
    }

    fn range(&mut self, ranges: &mut Ranges) -> Option<bool> {
        let (start, end) = (self.number()?, self.number()?);
        if start <= end {
            ranges.add(Ipv4Addr::from(start).into(), Ipv4Addr::from(end).into());
        }
        Some(start <= end)
    }
}

/// `rest` starts at the version. A list cut short counts as one bad entry; what came before is used.
fn read_p2b(rest: &[u8], ranges: &mut Ranges) -> usize {
    let mut bad = 0;
    let Some((version, body)) = rest.split_first() else {
        return 1;
    };
    let mut data = Binary(body);
    let whole = match version {
        1 | 2 => loop {
            if data.0.is_empty() {
                break Some(());
            }
            let Some(good) = data.skip_name().and_then(|()| data.range(ranges)) else {
                break None;
            };
            bad += usize::from(!good);
        },
        3 => (|| {
            for _ in 0..data.number()? {
                data.skip_name()?;
            }
            for _ in 0..data.number()? {
                data.number()?;
                bad += usize::from(!data.range(ranges)?);
            }
            Some(())
        })(),
        _ => None,
    };
    bad + usize::from(whole.is_none())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    #[test]
    fn a_written_list_is_read_back_the_same() {
        let list = b"a:1.0.0.0-1.0.0.20\n9.9.9.9\n::1\n2001:db8::/32\nfe80::1-fe80::ff\n";
        let (ranges, _) = parse(list).unwrap();
        assert_eq!(ranges.len(), 5);
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("ipfilter.p2p");
        for _ in 0..2 {
            write(&path, &ranges).unwrap();
            let (back, report) = parse(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!((back, report.bad), (ranges.clone(), 0));
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    fn blocks(r: &Ranges, ip: &str) -> bool {
        r.contains(ip.parse().unwrap())
    }

    #[test]
    fn text_lists_of_every_kind() {
        let text = "\u{feff}# a comment\n\
            Some: Company - Inc:1.2.3.0-1.2.3.255\n\
            v6 one:2001:db8::1-2001:db8::ff\n\
            001.002.004.000 - 001.002.004.255 , 000 , An organisation, with a comma\n\
            005.000.000.000 - 005.255.255.255 , 200 , Let through\n\
            10.20.0.0/16\n\
            2606:4700::/32\n\
            9.9.9.9\n\
            nonsense\n\
            backwards:9.0.0.2-9.0.0.1\n";
        let (r, report) = parse(text.as_bytes()).unwrap();
        for ip in [
            "1.2.3.77",
            "2001:db8::5",
            "1.2.4.9",
            "10.20.200.1",
            "2606:4700:1::1",
            "9.9.9.9",
        ] {
            assert!(blocks(&r, ip), "{ip}");
        }
        for ip in ["1.2.5.0", "5.1.1.1", "10.21.0.0", "9.9.9.8", "2001:db8::100"] {
            assert!(!blocks(&r, ip), "{ip}");
        }
        assert_eq!(report.bad, 2);
        assert_eq!(parse(b"hello\nworld\n"), Err(ListError::Empty));
        assert_eq!(parse(b""), Err(ListError::Empty));
    }

    #[test]
    fn networks_at_the_edges() {
        let all = |text: &str| parse(text.as_bytes()).unwrap().0;
        assert!(blocks(&all("0.0.0.0/0"), "255.255.255.255"));
        assert!(!blocks(&all("0.0.0.0/0"), "::1"));
        assert!(blocks(&all("1.1.1.1/32"), "1.1.1.1"));
        assert!(!blocks(&all("1.1.1.1/32"), "1.1.1.2"));
        assert!(blocks(&all("::/0"), "ffff::1"));
        assert_eq!(parse(b"1.1.1.1/33"), Err(ListError::Empty));
    }

    fn p2b(version: u8, body: &[u8]) -> Vec<u8> {
        [b"\xff\xff\xff\xff\xff\xff\xff\xffP2B".as_slice(), &[version], body].concat()
    }

    #[test]
    fn binary_lists_of_every_version() {
        let range = [1, 2, 3, 0, 1, 2, 3, 9];
        let named = [b"Name \xe9\0".as_slice(), &range].concat();
        for version in [1, 2] {
            let (r, report) = parse(&p2b(version, &named)).unwrap();
            assert!(blocks(&r, "1.2.3.9") && !blocks(&r, "1.2.3.10"));
            assert_eq!(report.bad, 0);
        }
        let third = [
            [0, 0, 0, 2].as_slice(),
            b"One\0Two\0",
            &[0, 0, 0, 2],
            &[0, 0, 0, 1],
            &range,
            &[0, 0, 0, 0],
            &[8, 0, 0, 0, 8, 0, 0, 1],
        ]
        .concat();
        let (r, report) = parse(&p2b(3, &third)).unwrap();
        assert!(blocks(&r, "1.2.3.1") && blocks(&r, "8.0.0.1"));
        assert_eq!(report.bad, 0);
        let (r, report) = parse(&p2b(3, &third[..third.len() - 2])).unwrap();
        assert!(blocks(&r, "1.2.3.1") && !blocks(&r, "8.0.0.1"));
        assert_eq!(report.bad, 1);
        assert_eq!(parse(&p2b(4, &named)), Err(ListError::Empty));
    }

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(data).unwrap();
            let packed = encoder.finish().unwrap();
            let at = u32::try_from(out.len()).unwrap().to_le_bytes();
            let size = u32::try_from(packed.len()).unwrap().to_le_bytes();
            let full = u32::try_from(data.len()).unwrap().to_le_bytes();
            let len = u16::try_from(name.len()).unwrap().to_le_bytes();
            let common = [
                &[20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0][..],
                &size,
                &full,
                &len,
                &[0, 0],
            ]
            .concat();
            out.extend([b"PK\x03\x04".as_slice(), &common, name.as_bytes(), &packed].concat());
            central.extend([b"PK\x01\x02\x14\0".as_slice(), &common, &[0; 10], &at, name.as_bytes()].concat());
        }
        let count = u16::try_from(files.len()).unwrap().to_le_bytes();
        let start = u32::try_from(out.len()).unwrap().to_le_bytes();
        let size = u32::try_from(central.len()).unwrap().to_le_bytes();
        out.extend(central);
        out.extend([b"PK\x05\x06\0\0\0\0".as_slice(), &count, &count, &size, &start, &[0, 0]].concat());
        out
    }

    #[test]
    fn packed_lists() {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(b"x:1.2.3.4-1.2.3.4\n").unwrap();
        assert!(blocks(&parse(&gz.finish().unwrap()).unwrap().0, "1.2.3.4"));
        let one = zip(&[
            ("ipfilter/", b""),
            ("ipfilter/list.dat", b"1.2.3.4 - 1.2.3.5 , 0 , x\n"),
        ]);
        assert!(blocks(&parse(&one).unwrap().0, "1.2.3.5"));
        let two = zip(&[("a", b"1.2.3.4\n"), ("b", b"1.2.3.4\n")]);
        assert_eq!(parse(&two), Err(ListError::Archive));
        assert_eq!(parse(&one[..40]), Err(ListError::Archive));
        assert_eq!(parse(b"\x1f\x8bbroken"), Err(ListError::Archive));
    }

    #[test]
    fn a_small_file_cannot_unpack_without_end() {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        let line = vec![b'#'; 1 << 20];
        for _ in 0..=64 {
            gz.write_all(&line).unwrap();
        }
        assert_eq!(parse(&gz.finish().unwrap()), Err(ListError::TooLarge));
    }
}
