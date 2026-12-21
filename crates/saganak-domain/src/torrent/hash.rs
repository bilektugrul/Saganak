use std::fmt::Write;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A torrent's identity: the SHA-1 of its v1 info dictionary, the SHA-256 of its v2 one, or both for a hybrid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InfoHash {
    pub v1: Option<[u8; 20]>,
    pub v2: Option<[u8; 32]>,
}

impl InfoHash {
    pub const fn v1(bytes: [u8; 20]) -> Self {
        Self {
            v1: Some(bytes),
            v2: None,
        }
    }

    /// The text that names the torrent everywhere: the v1 hash in hex when there is one, else the v2 hash.
    pub fn key(&self) -> String {
        match (&self.v1, &self.v2) {
            (Some(v1), _) => hex(v1),
            (None, Some(v2)) => hex(v2),
            (None, None) => String::new(),
        }
    }

    /// 40 hex digits (v1), 64 (v2), or both joined with `:`.
    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.trim();
        match s.split_once(':') {
            Some((a, b)) => Some(Self {
                v1: Some(unhex(a)?),
                v2: Some(unhex(b)?),
            }),
            None if s.len() == 40 => Some(Self::v1(unhex(s)?)),
            None if s.len() == 64 => Some(Self {
                v1: None,
                v2: Some(unhex(s)?),
            }),
            None => None,
        }
    }

    /// The 32-letter base32 form some magnet links use for a v1 hash.
    pub fn from_base32(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.len() != 32 {
            return None;
        }
        let mut out = [0u8; 20];
        let mut bits: u64 = 0;
        let mut count = 0;
        let mut at = 0;
        for c in s.bytes() {
            let value = match c.to_ascii_uppercase() {
                c @ b'A'..=b'Z' => c - b'A',
                c @ b'2'..=b'7' => c - b'2' + 26,
                _ => return None,
            };
            bits = (bits << 5) | u64::from(value);
            count += 5;
            if count >= 8 {
                count -= 8;
                out[at] = u8::try_from((bits >> count) & 0xff).ok()?;
                at += 1;
            }
        }
        Some(Self::v1(out))
    }

    fn text(&self) -> String {
        match (&self.v1, &self.v2) {
            (Some(v1), Some(v2)) => format!("{}:{}", hex(v1), hex(v2)),
            _ => self.key(),
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

impl Serialize for InfoHash {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.text())
    }
}

impl<'de> Deserialize<'de> for InfoHash {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        Self::from_hex(&text).ok_or_else(|| serde::de::Error::custom("not an info hash"))
    }
}
