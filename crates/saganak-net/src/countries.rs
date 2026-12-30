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
