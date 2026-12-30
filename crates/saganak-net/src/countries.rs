//! The countries of IP addresses, from the table `scripts/countries.mjs` writes.

use std::io::Read as _;
use std::net::IpAddr;
use std::slice::Iter;

use flate2::read::DeflateDecoder;

use crate::addr::{embedded_v4, is_public};

/// The month it is of, then the ranges of IPv4 and those of IPv6. Each part has its length and is packed: how many
/// ranges there are, how far each begins after the one before, and the country of each.
const TABLE: &[u8] = include_bytes!("../data/countries.bin");
const MONTH: usize = 8;
/// The two letters of each country, in the order of the table and of the flags.
const CODES: &str = include_str!("../data/codes.txt");
const UNKNOWN: u8 = u8::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Country(u8);

impl Country {
    fn at(index: u8) -> Option<Self> {
        (usize::from(index) * 3 < CODES.len()).then_some(Self(index))
    }

    pub fn from_code(code: &str) -> Option<Self> {
        let index = CODES.split(' ').position(|c| c == code)?;
        u8::try_from(index).ok().map(Self)
    }

    /// Its two letters, such as "TR".
    pub fn code(self) -> &'static str {
        let start = usize::from(self.0) * 3;
        &CODES[start..start + 2]
    }

    /// Its place among the flags.
    pub const fn index(self) -> u8 {
        self.0
    }
}

/// The countries of `addresses`, in their order. Every call unpacks the table, so ask for many at once.
pub fn find(addresses: &[IpAddr]) -> Vec<Option<Country>> {
    let mut found = vec![None; addresses.len()];
    let mut wanted = [Vec::new(), Vec::new()];
    for (i, ip) in addresses.iter().enumerate() {
        if let Some((part, key)) = place(*ip) {
            wanted[part].push((key, i));
        }
    }
    let mut table = TABLE.get(MONTH..).unwrap_or_default();
    for mut wanted in wanted {
        let Some((packed, rest)) = split_part(table) else { break };
        table = rest;
        if !wanted.is_empty() {
            wanted.sort_unstable();
            walk(packed, &wanted, &mut found);
        }
    }
    found
}

/// The part of the table an address is in, and its key there; none for one that belongs to no country.
fn place(ip: IpAddr) -> Option<(usize, u64)> {
    if !is_public(ip) {
        return None;
    }
    let v6 = match ip {
        IpAddr::V4(v4) => return Some((0, u32::from(v4).into())),
        IpAddr::V6(v6) => v6,
    };
    if let Some(v4) = embedded_v4(v6) {
        return Some((0, u32::from(v4).into()));
    }
    let [a, b, c, ..] = v6.segments().map(u64::from);
    // Teredo's addresses all count as American.
    ((a, b) != (0x2001, 0)).then_some((1, a << 32 | b << 16 | c))
}

fn split_part(table: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = table.split_first_chunk()?;
    rest.split_at_checked(u32::from_le_bytes(*length) as usize)
}

/// Puts the countries of the `wanted` keys, which are in order, at their places in `found`.
fn walk(packed: &[u8], wanted: &[(u64, usize)], found: &mut [Option<Country>]) {
    let mut bytes = Vec::new();
    if DeflateDecoder::new(packed).read_to_end(&mut bytes).is_err() {
        return;
    }
    let Some((count, rest)) = bytes.split_first_chunk() else {
        return;
    };
    let gaps = rest.len().checked_sub(u32::from_le_bytes(*count) as usize);
    let Some((gaps, countries)) = gaps.map(|length| rest.split_at(length)) else {
        return;
    };
    let mut gaps = gaps.iter();
    let mut wanted = wanted.iter().peekable();
    let mut start: u64 = 0;
    let mut country = UNKNOWN;
    for next in countries {
        let Some(gap) = number(&mut gaps) else { return };
        start = start.saturating_add(gap);
        while let Some((_, i)) = wanted.next_if(|(key, _)| *key < start) {
            found[*i] = Country::at(country);
        }
        if wanted.peek().is_none() {
            return;
        }
        country = *next;
    }
    for (_, i) in wanted {
        found[*i] = Country::at(country);
    }
}

/// Seven bits a byte, the lowest first; the highest bit says that more follow.
fn number(bytes: &mut Iter<'_, u8>) -> Option<u64> {
    let mut value = 0;
    for shift in (0..u64::BITS).step_by(7) {
        let byte = bytes.next()?;
        value |= u64::from(byte & 0x7f) << shift;
        if *byte < 0x80 {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use flate2::Compression;
    use flate2::write::DeflateEncoder;

    use super::*;

    /// From 0 on the first country, from 10 on none and from 310 on the second.
    const RANGES: [u8; 11] = [3, 0, 0, 0, 0, 10, 0xac, 2, 0, UNKNOWN, 1];

    fn pack(bytes: &[u8]) -> Vec<u8> {
        let mut deflate = DeflateEncoder::new(Vec::new(), Compression::fast());
        deflate.write_all(bytes).expect("it packs");
        deflate.finish().expect("it packs")
    }

    fn walked(packed: &[u8], key: u64) -> Option<Country> {
        let mut found = [None];
        walk(packed, &[(key, 0)], &mut found);
        found[0]
    }

    #[test]
    fn one_walk_finds_every_address() {
        let wanted = [(0, 3), (9, 1), (10, 0), (309, 4), (310, 2), (310, 6), (u64::MAX, 5)];
        let mut found = [None; 7];
        walk(&pack(&RANGES), &wanted, &mut found);
        let [first, second] = [Some(Country(0)), Some(Country(1))];
        assert_eq!(found, [None, first, second, first, None, second, second]);
    }

    #[test]
    fn a_broken_table_tells_no_country() {
        assert_eq!(walked(&pack(&RANGES), 500), Some(Country(1)));
        for length in 0..RANGES.len() {
            assert_eq!(walked(&pack(&RANGES[..length]), 500), None, "{length} bytes");
        }
        assert_eq!(walked(&pack(&RANGES)[..4], 500), None);
    }

    #[test]
    fn addresses_are_looked_up_where_they_belong() {
        let at = |text: &str| place(text.parse().expect("an address"));
        for text in ["8.8.4.4", "::ffff:8.8.4.4", "64:ff9b::808:404", "2002:808:404::1"] {
            assert_eq!(at(text), Some((0, 0x0808_0404)), "{text}");
        }
        assert_eq!(at("2a02:e0:1:2::3"), Some((1, 0x2a02_00e0_0001)));
        for text in ["10.0.0.1", "::ffff:10.0.0.1", "100.64.0.1", "fe80::1", "2001:0:4136::1"] {
            assert_eq!(at(text), None, "{text}");
        }
    }

    #[test]
    fn the_built_in_table_is_whole() {
        let mut table = &TABLE[MONTH..];
        for name in ["IPv4", "IPv6"] {
            let (packed, rest) = split_part(table).expect("a part");
            table = rest;
            let mut bytes = Vec::new();
            DeflateDecoder::new(packed).read_to_end(&mut bytes).expect("it unpacks");
            let (count, rest) = bytes.split_first_chunk().expect("a count");
            let count = u32::from_le_bytes(*count) as usize;
            assert!(count > 100_000, "{name}: {count} ranges");
            let (gaps, countries) = rest.split_at(rest.len() - count);
            let mut gaps = gaps.iter();
            assert_eq!(number(&mut gaps), Some(0), "{name} begins at 0");
            for i in 1..count {
                assert!(number(&mut gaps).is_some_and(|gap| gap > 0), "{name}: range {i}");
            }
            assert_eq!(gaps.len(), 0, "{name}");
            assert!(
                countries.iter().all(|c| *c == UNKNOWN || Country::at(*c).is_some()),
                "{name}"
            );
        }
        assert_eq!(table.len(), 0);
    }

    #[test]
    fn countries_have_two_letters() {
        assert_eq!(CODES.split(' ').count(), 250);
        for (i, code) in (0..).zip(CODES.split(' ')) {
            assert_eq!(Country::at(i).map(Country::code), Some(code));
            assert_eq!(Country::from_code(code).map(Country::index), Some(i));
        }
        assert_eq!((Country::at(250), Country::from_code("ZZ")), (None, None));
    }
}
