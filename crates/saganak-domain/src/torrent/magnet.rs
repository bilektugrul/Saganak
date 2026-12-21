//! Magnet links: reading them, writing them, and a form safe for the log.

use std::net::SocketAddr;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

use super::{InfoHash, hex};

const MAX_LEN: usize = 8 * 1024;
const MAX_SELECTED: usize = 100_000;
const VALUE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Magnet {
    pub hash: InfoHash,
    pub name: Option<String>,
    pub trackers: Vec<String>,
    pub web_seeds: Vec<String>,
    pub peers: Vec<SocketAddr>,
    /// File indexes to download (`so`); empty for all.
    pub select_only: Vec<u32>,
    pub size: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MagnetError {
    #[error("not a magnet link")]
    NotMagnet,
    #[error("the magnet link has no torrent hash")]
    NoHash,
    #[error("the magnet link's torrent hash is invalid")]
    BadHash,
    #[error("the magnet link is too long")]
    TooLong,
}

/// # Errors
/// When `text` isn't a magnet link with a usable torrent hash.
pub fn parse(text: &str) -> Result<Magnet, MagnetError> {
    let text = text.trim();
    if text.len() > MAX_LEN {
        return Err(MagnetError::TooLong);
    }
    let query = text
        .get(..8)
        .filter(|head| head.eq_ignore_ascii_case("magnet:?"))
        .map(|_| &text[8..])
        .ok_or(MagnetError::NotMagnet)?;
    let mut v1 = None;
    let mut v2 = None;
    let mut saw_hash = false;
    let mut magnet = Magnet {
        hash: InfoHash { v1: None, v2: None },
        name: None,
        trackers: Vec::new(),
        web_seeds: Vec::new(),
        peers: Vec::new(),
        select_only: Vec::new(),
        size: None,
    };
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, raw) = pair.split_once('=').unwrap_or((pair, ""));
        let value = decode(raw);
        match base_key(key).as_str() {
            "xt" => {
                saw_hash = true;
                let lower = value.to_ascii_lowercase();
                if let Some(h) = lower.strip_prefix("urn:btih:") {
                    v1 = v1.or_else(|| v1_hash(h));
                } else if let Some(h) = lower.strip_prefix("urn:btmh:1220") {
                    v2 = v2.or_else(|| InfoHash::from_hex(h).and_then(|x| x.v2));
                }
            }
            "dn" => magnet.name = Some(decode(&raw.replace('+', " "))).filter(|n| !n.trim().is_empty()),
            "tr" if !value.is_empty() => magnet.trackers.push(value),
            "ws" if !value.is_empty() => magnet.web_seeds.push(value),
            "x.pe" => magnet.peers.extend(value.parse::<SocketAddr>()),
            "so" => magnet.select_only = selection(&value),
            "xl" => magnet.size = value.parse().ok(),
            _ => {}
        }
    }
    if v1.is_none() && v2.is_none() {
        return Err(if saw_hash {
            MagnetError::BadHash
        } else {
            MagnetError::NoHash
        });
    }
    magnet.hash = InfoHash { v1, v2 };
    Ok(magnet)
}

/// A bare info hash pasted on its own: 40 hex digits or 32 base32 letters (v1), or 64 hex digits (v2).
pub fn from_bare_hash(text: &str) -> Option<Magnet> {
    let text = text.trim();
    let hash = if text.len() == 32 {
        InfoHash::from_base32(text)?
    } else if (text.len() == 40 || text.len() == 64) && !text.contains(':') {
        InfoHash::from_hex(&text.to_ascii_lowercase())?
    } else {
        return None;
    };
    Some(Magnet {
        hash,
        name: None,
        trackers: Vec::new(),
        web_seeds: Vec::new(),
        peers: Vec::new(),
        select_only: Vec::new(),
        size: None,
    })
}

pub fn build(hash: &InfoHash, name: Option<&str>, trackers: &[String]) -> String {
    let mut out = bare(hash, name);
    for tracker in trackers {
        out.push_str("&tr=");
        out.extend(utf8_percent_encode(tracker, VALUE));
    }
    out
}

/// The form kept as the download's address: only the hash and the name, no trackers or passkeys.
pub fn bare(hash: &InfoHash, name: Option<&str>) -> String {
    let mut out = String::from("magnet:?");
    let mut first = true;
    if let Some(v1) = &hash.v1 {
        out.push_str("xt=urn:btih:");
        out.push_str(&hex(v1));
        first = false;
    }
    if let Some(v2) = &hash.v2 {
        if !first {
            out.push('&');
        }
        out.push_str("xt=urn:btmh:1220");
        out.push_str(&hex(v2));
    }
    if let Some(name) = name.filter(|n| !n.is_empty()) {
        out.push_str("&dn=");
        out.extend(utf8_percent_encode(name, VALUE));
    }
    out
}

/// For the log: trackers, web seeds and peers are dropped (they may carry passkeys) and hashes shortened.
pub fn redact(text: &str) -> String {
    let Some((head, query)) = text.split_once('?') else {
        return text.to_owned();
    };
    let kept: Vec<String> = query
        .split('&')
        .filter(|p| {
            !matches!(
                base_key(p.split_once('=').map_or(*p, |(k, _)| k)).as_str(),
                "tr" | "ws" | "x.pe"
            )
        })
        .map(|p| match p.split_once('=') {
            Some((key, value)) if base_key(key) == "xt" => {
                let cut = value.rfind(':').map_or(0, |i| i + 1);
                let hash = &value[cut..];
                let short: String = hash.chars().take(8).collect();
                let more = if hash.chars().count() > 8 { "…" } else { "" };
                format!("{key}={}{short}{more}", &value[..cut])
            }
            _ => p.to_owned(),
        })
        .collect();
    format!("{head}?{}", kept.join("&"))
}

fn base_key(key: &str) -> String {
    let key = key.to_ascii_lowercase();
    if key == "x.pe" || key.starts_with("x.pe.") {
        return "x.pe".into();
    }
    match key.split_once('.') {
        Some((base, index)) if index.bytes().all(|b| b.is_ascii_digit()) => base.to_owned(),
        _ => key,
    }
}

fn decode(raw: &str) -> String {
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

fn v1_hash(text: &str) -> Option<[u8; 20]> {
    match text.len() {
        40 => InfoHash::from_hex(text)?.v1,
        32 => InfoHash::from_base32(text)?.v1,
        _ => None,
    }
}

/// `0,2,4-6` → `[0, 2, 4, 5, 6]`, at most 100 000 indexes.
fn selection(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for part in text.split(',') {
        let (from, to) = match part.split_once('-') {
            Some((a, b)) => (a.trim().parse::<u32>(), b.trim().parse::<u32>()),
            None => (part.trim().parse(), part.trim().parse()),
        };
        let (Ok(from), Ok(to)) = (from, to) else { continue };
        for i in from..=to.max(from) {
            if out.len() >= MAX_SELECTED {
                return out;
            }
            out.push(i);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEX: &str = "c12fe1c06bba254a9dc9f519b335aa7c1367a88a";

    #[test]
    fn reads_every_field() {
        let m = parse(&format!(
            "magnet:?xt=urn:btih:{}&dn=Big+Buck%20Bunny&tr=udp%3A%2F%2Ft.example%3A80&tr.1=http://b/announce\
             &ws=https%3A%2F%2Fw.example%2Ff&x.pe=10.0.0.1:6881&x.pe=bad&so=0,2,4-6&xl=1024&zz=1",
            HEX.to_uppercase()
        ))
        .expect("a magnet");
        assert_eq!(m.hash.key(), HEX);
        assert_eq!(m.name.as_deref(), Some("Big Buck Bunny"));
        assert_eq!(m.trackers, ["udp://t.example:80", "http://b/announce"]);
        assert_eq!(m.web_seeds, ["https://w.example/f"]);
        assert_eq!(m.peers, ["10.0.0.1:6881".parse::<SocketAddr>().expect("an address")]);
        assert_eq!(m.select_only, [0, 2, 4, 5, 6]);
        assert_eq!(m.size, Some(1024));
    }

    #[test]
    fn hash_forms_and_errors() {
        let b32 = parse("magnet:?xt=urn:btih:MFRGGZDFMZTWQ2LKNNWG23TPOBYXE43U").expect("base32");
        assert_eq!(b32.hash.key(), "6162636465666768696a6b6c6d6e6f7071727374");
        let v2 = parse(&format!("magnet:?xt=urn:btmh:1220{}", "ab".repeat(32))).expect("v2");
        assert_eq!((v2.hash.v1, v2.hash.v2), (None, Some([0xab; 32])));
        let hybrid = parse(&format!(
            "magnet:?xt=urn:btih:{HEX}&xt=urn:btmh:1220{}",
            "cd".repeat(32)
        ))
        .expect("hybrid");
        assert!(hybrid.hash.v1.is_some() && hybrid.hash.v2.is_some());
        assert_eq!(parse("https://example.com"), Err(MagnetError::NotMagnet));
        assert_eq!(parse("magnet:?dn=x"), Err(MagnetError::NoHash));
        assert_eq!(parse("magnet:?xt=urn:btih:123"), Err(MagnetError::BadHash));
        assert_eq!(
            parse(&format!("magnet:?xt=urn:btih:{HEX}&dn={}", "a".repeat(9000))),
            Err(MagnetError::TooLong)
        );
        assert_eq!(selection("0-200000").len(), MAX_SELECTED);
    }

    #[test]
    fn bare_hashes() {
        assert_eq!(from_bare_hash(HEX).map(|m| m.hash.key()), Some(HEX.to_owned()));
        assert_eq!(
            from_bare_hash(&HEX.to_uppercase()).map(|m| m.hash.key()),
            Some(HEX.to_owned())
        );
        assert!(from_bare_hash("MFRGGZDFMZTWQ2LKNNWG23TPOBYXE43U").is_some());
        assert!(from_bare_hash(&"ef".repeat(32)).is_some_and(|m| m.hash.v2.is_some()));
        assert!(from_bare_hash("hello").is_none());
    }

    #[test]
    fn build_round_trips() {
        let trackers = vec![
            "udp://t.example:80/announce?passkey=abc&x=1".to_owned(),
            "http://b/a".to_owned(),
        ];
        for name in [None, Some("Çok güzel & tuhaf/ad?.mkv")] {
            let hash = InfoHash::from_hex(HEX).expect("a hash");
            let back = parse(&build(&hash, name, &trackers)).expect("it parses");
            assert_eq!(back.hash, hash);
            assert_eq!(back.name.as_deref(), name);
            assert_eq!(back.trackers, trackers);
            let bare_back = parse(&bare(&hash, name)).expect("it parses");
            assert_eq!(bare_back.trackers, Vec::<String>::new());
        }
    }

    #[test]
    fn redact_hides_trackers_and_shortens_hashes() {
        let text = format!(
            "magnet:?xt=urn:btih:{HEX}&dn=Film&tr=http%3A%2F%2Ft%2Fannounce%3Fpasskey%3Dsecret&tr.2=udp://x\
             &ws=http://w&x.pe=1.2.3.4:5"
        );
        let out = redact(&text);
        for gone in ["announce", "passkey", "secret", "tr=", "ws=", "x.pe", HEX] {
            assert!(!out.contains(gone), "{gone} in {out}");
        }
        assert!(
            out.contains("dn=Film") && out.contains("xt=urn:btih:c12fe1c0…"),
            "{out}"
        );
    }
}
