//! Reading `.torrent` files and rewriting their tracker lists.

use saganak_domain::bencode::{self, Value};
use saganak_domain::settings::Settings;
use saganak_domain::torrent::{InfoHash, RelPath, TorrentFile, TorrentMeta};
use sha1::{Digest as _, Sha1};
use sha2::Sha256;

use crate::TorrentError;

const MIN_PIECE: i64 = 16 * 1024;
const MAX_PIECE: i64 = 256 * 1024 * 1024;
const MAX_FILES: usize = 1_000_000;
const MAX_TOTAL: u64 = 16 << 40;

/// Read limits; the defaults are qBittorrent's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadLimits {
    pub max_bytes: usize,
    pub max_depth: u32,
    pub max_tokens: u32,
}

impl ReadLimits {
    /// For files the app has already read once with the user's own limits.
    pub(crate) const KNOWN: Self = Self {
        max_bytes: 512 * 1024 * 1024,
        max_depth: 200,
        max_tokens: 100_000_000,
    };

    /// The user's limits, within what the app can handle.
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            max_bytes: usize::from(s.torrent_file_limit_mib.clamp(1, 512)) * 1024 * 1024,
            max_depth: u32::from(s.torrent_bdecode_depth.clamp(10, 200)),
            max_tokens: s.torrent_bdecode_tokens.clamp(10_000, 100_000_000),
        }
    }
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_bytes: 100 * 1024 * 1024,
            max_depth: 100,
            max_tokens: 10_000_000,
        }
    }
}

fn damaged(what: impl Into<String>) -> TorrentError {
    TorrentError::Damaged(what.into())
}

fn root<'a>(bytes: &'a [u8], limits: &ReadLimits) -> Result<Value<'a>, TorrentError> {
    if bytes.len() > limits.max_bytes {
        return Err(damaged("file too large"));
    }
    let root = bencode::parse(bytes, limits.max_depth, limits.max_tokens)?;
    if !matches!(root, Value::Dict(_)) {
        return Err(damaged("not a torrent"));
    }
    Ok(root)
}

/// The `info` dictionary exactly as it is in the file; its hash is the torrent's.
pub fn info_bytes(bytes: &[u8]) -> Result<&[u8], TorrentError> {
    let root = root(bytes, &ReadLimits::KNOWN)?;
    let span = root.entry("info").ok_or_else(|| damaged("no info"))?.span.clone();
    Ok(&bytes[span])
}

fn utf8_text(dict: &Value<'_>, key: &str) -> Option<String> {
    dict.get(&format!("{key}.utf-8"))
        .or_else(|| dict.get(key))
        .and_then(Value::text)
}

fn size(value: Option<&Value<'_>>) -> Result<u64, TorrentError> {
    value
        .and_then(Value::int)
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(|| damaged("bad file length"))
}

fn files(info: &Value<'_>, name: &str) -> Result<Vec<TorrentFile>, TorrentError> {
    let Some(list) = info.get("files") else {
        let length = size(info.get("length"))?;
        return Ok(vec![TorrentFile {
            path: RelPath::from_parts(&[name]),
            size: length,
            offset: 0,
            padding: false,
            attr: info.get("attr").and_then(Value::text),
        }]);
    };
    let list = list.list().ok_or_else(|| damaged("bad file list"))?;
    if list.len() > MAX_FILES {
        return Err(damaged("too many files"));
    }
    let mut offset: u64 = 0;
    let mut out = Vec::with_capacity(list.len());
    for file in list {
        let length = size(file.get("length"))?;
        let parts = file
            .get("path.utf-8")
            .or_else(|| file.get("path"))
            .and_then(Value::list)
            .ok_or_else(|| damaged("file without a path"))?;
        let parts: Vec<String> = parts.iter().filter_map(Value::text).collect();
        if parts.is_empty() || parts.iter().any(String::is_empty) {
            return Err(damaged("empty file name"));
        }
        let attr = file.get("attr").and_then(Value::text);
        out.push(TorrentFile {
            path: RelPath::from_parts(&parts),
            size: length,
            offset,
            padding: attr.as_deref().is_some_and(|a| a.contains('p')),
            attr,
        });
        offset = offset.checked_add(length).ok_or_else(|| damaged("too large"))?;
    }
    Ok(out)
}

fn trackers(root: &Value<'_>) -> Vec<Vec<String>> {
    let tiers: Vec<Vec<String>> = root
        .get("announce-list")
        .and_then(Value::list)
        .map_or_else(Vec::new, |tiers| {
            tiers
                .iter()
                .filter_map(Value::list)
                .map(|t| {
                    t.iter()
                        .filter_map(Value::text)
                        .filter(|u| !u.trim().is_empty())
                        .collect::<Vec<_>>()
                })
                .filter(|t| !t.is_empty())
                .collect()
        });
    if !tiers.is_empty() {
        return tiers;
    }
    root.get("announce")
        .and_then(Value::text)
        .filter(|u| !u.trim().is_empty())
        .map_or_else(Vec::new, |u| vec![vec![u]])
}

fn web_seeds(root: &Value<'_>) -> Vec<String> {
    match root.get("url-list") {
        Some(Value::Bytes(_)) => root.get("url-list").and_then(Value::text).into_iter().collect(),
        Some(Value::List(items)) => items.iter().filter_map(Value::text).collect(),
        _ => Vec::new(),
    }
    .into_iter()
    .filter(|u| !u.trim().is_empty())
    .collect()
}

/// # Errors
/// The file isn't a torrent, breaks a limit, describes impossible sizes, or is `BitTorrent` v2 only.
pub fn read(bytes: &[u8], limits: &ReadLimits) -> Result<TorrentMeta, TorrentError> {
    let root = root(bytes, limits)?;
    let info_entry = root.entry("info").ok_or_else(|| damaged("no info"))?;
    let info = &info_entry.value;
    let info_raw = &bytes[info_entry.span.clone()];
    let v2 = info.get("meta version").and_then(Value::int) == Some(2);
    let has_v1 = info.get("pieces").is_some() && (info.get("files").is_some() || info.get("length").is_some());
    if !has_v1 {
        return Err(if v2 { TorrentError::V2Only } else { damaged("no pieces") });
    }
    let name = utf8_text(info, "name")
        .filter(|n| !n.is_empty())
        .ok_or_else(|| damaged("no name"))?;
    let piece_length = info
        .get("piece length")
        .and_then(Value::int)
        .ok_or_else(|| damaged("no piece length"))?;
    if !(MIN_PIECE..=MAX_PIECE).contains(&piece_length) {
        return Err(damaged(format!("piece length {piece_length}")));
    }
    let files = files(info, &name)?;
    let total = files
        .iter()
        .try_fold(0_u64, |sum, f| sum.checked_add(f.size))
        .ok_or_else(|| damaged("too large"))?;
    if total == 0 || total > MAX_TOTAL {
        return Err(damaged(format!("total size {total}")));
    }
    let hashes = info
        .get("pieces")
        .and_then(Value::bytes)
        .ok_or_else(|| damaged("bad pieces"))?;
    let piece = u64::try_from(piece_length).unwrap_or(1);
    let pieces = total.div_ceil(piece);
    if hashes.len() % 20 != 0 || (hashes.len() / 20) as u64 != pieces {
        return Err(damaged("piece hashes don't match the size"));
    }
    let hash = InfoHash {
        v1: Some(Sha1::digest(info_raw).into()),
        v2: v2.then(|| Sha256::digest(info_raw).into()),
    };
    Ok(TorrentMeta {
        hash,
        name,
        total,
        piece_length: u32::try_from(piece_length).unwrap_or(u32::MAX),
        pieces: u32::try_from(pieces).map_err(|_| damaged("too many pieces"))?,
        private: info.get("private").and_then(Value::int) == Some(1),
        files,
        trackers: trackers(&root),
        web_seeds: web_seeds(&root),
        comment: utf8_text(&root, "comment"),
        created_by: root.get("created by").and_then(Value::text),
        creation_date: root.get("creation date").and_then(Value::int),
        source: info.get("source").and_then(Value::text),
    })
}

/// The tracker and web seed lists to write into a torrent file.
pub struct Rewrite<'a> {
    pub trackers: &'a [Vec<String>],
    pub web_seeds: &'a [String],
}

/// The same file with only `announce`, `announce-list` and `url-list` replaced; everything else, the `info`
/// dictionary above all, is copied byte for byte.
///
/// # Errors
/// The file isn't a torrent.
pub fn rewrite(bytes: &[u8], with: &Rewrite<'_>) -> Result<Vec<u8>, TorrentError> {
    let Value::Dict(entries) = root(bytes, &ReadLimits::KNOWN)? else {
        return Err(damaged("not a torrent"));
    };
    let replaced: [&[u8]; 3] = [b"announce", b"announce-list", b"url-list"];
    let mut parts: Vec<(Vec<u8>, Vec<u8>)> = entries
        .iter()
        .filter(|e| !replaced.contains(&e.key))
        .map(|e| (e.key.to_vec(), bytes[e.span.clone()].to_vec()))
        .collect();
    let tiers: Vec<&Vec<String>> = with.trackers.iter().filter(|t| !t.is_empty()).collect();
    if let Some(first) = tiers.first().and_then(|t| t.first()) {
        let mut value = Vec::new();
        bencode::put_bytes(&mut value, first.as_bytes());
        parts.push((b"announce".to_vec(), value));
        let mut list = vec![b'l'];
        for tier in &tiers {
            bencode::put_strings(&mut list, tier);
        }
        list.push(b'e');
        parts.push((b"announce-list".to_vec(), list));
    }
    if !with.web_seeds.is_empty() {
        let mut list = Vec::new();
        bencode::put_strings(&mut list, with.web_seeds);
        parts.push((b"url-list".to_vec(), list));
    }
    parts.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::with_capacity(bytes.len());
    out.push(b'd');
    for (key, value) in parts {
        bencode::put_bytes(&mut out, &key);
        out.extend_from_slice(&value);
    }
    out.push(b'e');
    Ok(out)
}

/// The torrent's file to give to others; without its trackers it carries no private key.
///
/// # Errors
/// The file isn't a torrent.
pub fn export(bytes: &[u8], with_trackers: bool) -> Result<Vec<u8>, TorrentError> {
    if with_trackers {
        read(bytes, &ReadLimits::KNOWN).map(|_| bytes.to_vec())
    } else {
        let none = Rewrite {
            trackers: &[],
            web_seeds: &[],
        };
        rewrite(bytes, &none)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    enum B {
        I(i64),
        S(&'static str),
        Raw(Vec<u8>),
        L(Vec<B>),
        D(Vec<(&'static str, B)>),
    }

    fn enc(b: &B, out: &mut Vec<u8>) {
        match b {
            B::I(n) => out.extend_from_slice(format!("i{n}e").as_bytes()),
            B::S(s) => bencode::put_bytes(out, s.as_bytes()),
            B::Raw(r) => bencode::put_bytes(out, r),
            B::L(items) => {
                out.push(b'l');
                for i in items {
                    enc(i, out);
                }
                out.push(b'e');
            }
            B::D(entries) => {
                let mut sorted: Vec<&(&str, B)> = entries.iter().collect();
                sorted.sort_by_key(|e| e.0);
                out.push(b'd');
                for (k, v) in sorted {
                    bencode::put_bytes(out, k.as_bytes());
                    enc(v, out);
                }
                out.push(b'e');
            }
        }
    }

    fn bytes(b: &B) -> Vec<u8> {
        let mut out = Vec::new();
        enc(b, &mut out);
        out
    }

    fn file(path: &[&'static str], length: i64, attr: Option<&'static str>) -> B {
        let mut entries = vec![
            ("length", B::I(length)),
            ("path", B::L(path.iter().map(|p| B::S(p)).collect())),
        ];
        if let Some(a) = attr {
            entries.push(("attr", B::S(a)));
        }
        B::D(entries)
    }

    fn multi(extra_info: Vec<(&'static str, B)>) -> B {
        let total: i64 = 16_384 + 100 + 16_284 + 5;
        let pieces = usize::try_from(total.unsigned_abs().div_ceil(16_384)).unwrap();
        let mut info = vec![
            ("name", B::S("Pack")),
            ("piece length", B::I(16_384)),
            ("pieces", B::Raw(vec![7; 20 * pieces])),
            (
                "files",
                B::L(vec![
                    file(&["a", "1.mkv"], 16_384 + 100, None),
                    file(&[".pad", "16284"], 16_284, Some("p")),
                    file(&["b.txt"], 5, Some("x")),
                ]),
            ),
        ];
        info.extend(extra_info);
        B::D(vec![
            ("announce", B::S("http://t.example/a")),
            (
                "announce-list",
                B::L(vec![
                    B::L(vec![B::S("http://t.example/a")]),
                    B::L(vec![B::S("udp://u.example:1")]),
                ]),
            ),
            ("comment", B::S("hello")),
            ("creation date", B::I(1_700_000_000)),
            ("info", B::D(info)),
            ("url-list", B::S("https://seed.example/")),
        ])
    }

    #[test]
    fn limits_come_from_the_settings_within_reason() {
        assert_eq!(ReadLimits::from_settings(&Settings::default()), ReadLimits::default());
        let wild = Settings {
            torrent_file_limit_mib: 0,
            torrent_bdecode_depth: 60_000,
            torrent_bdecode_tokens: 1,
            ..Settings::default()
        };
        let limits = ReadLimits::from_settings(&wild);
        assert_eq!(limits.max_bytes, 1024 * 1024);
        assert_eq!(
            (limits.max_depth, limits.max_tokens),
            (ReadLimits::KNOWN.max_depth, 10_000)
        );
    }

    #[test]
    fn reads_a_multi_file_torrent() {
        let data = bytes(&multi(vec![("private", B::I(1)), ("source", B::S("SRC"))]));
        let meta = read(&data, &ReadLimits::default()).unwrap();
        assert_eq!(meta.name, "Pack");
        assert_eq!(meta.total, 16_384 + 100 + 16_284 + 5);
        assert_eq!(meta.pieces, 3);
        assert!(meta.private);
        assert_eq!(meta.files.len(), 3);
        assert_eq!(meta.files[0].path.as_str(), "a/1.mkv");
        assert!(meta.files[1].padding);
        assert_eq!(meta.files[2].offset, 16_384 + 100 + 16_284);
        assert_eq!(meta.files[2].attr.as_deref(), Some("x"));
        assert_eq!(meta.trackers.len(), 2);
        assert_eq!(meta.web_seeds, ["https://seed.example/"]);
        assert_eq!(meta.comment.as_deref(), Some("hello"));
        assert_eq!(meta.source.as_deref(), Some("SRC"));
        assert_eq!(meta.hash.v1, Some(Sha1::digest(info_bytes(&data).unwrap()).into()));
        assert_eq!(meta.hash.v2, None);
    }

    #[test]
    fn hybrid_v2_only_and_utf8_names() {
        let hybrid = bytes(&multi(vec![("meta version", B::I(2)), ("file tree", B::D(vec![]))]));
        let meta = read(&hybrid, &ReadLimits::default()).unwrap();
        assert!(meta.hash.v1.is_some() && meta.hash.v2.is_some());
        let v2_only = bytes(&B::D(vec![(
            "info",
            B::D(vec![
                ("meta version", B::I(2)),
                ("name", B::S("x")),
                ("piece length", B::I(16_384)),
                ("file tree", B::D(vec![])),
            ]),
        )]));
        assert!(matches!(
            read(&v2_only, &ReadLimits::default()),
            Err(TorrentError::V2Only)
        ));
        let single = bytes(&B::D(vec![(
            "info",
            B::D(vec![
                ("name", B::Raw(vec![0xff, b'x'])),
                ("name.utf-8", B::S("Şarkı.flac")),
                ("piece length", B::I(16_384)),
                ("pieces", B::Raw(vec![1; 20])),
                ("length", B::I(10)),
            ]),
        )]));
        let meta = read(&single, &ReadLimits::default()).unwrap();
        assert_eq!(meta.name, "Şarkı.flac");
        assert_eq!(meta.files[0].path.as_str(), "Şarkı.flac");
        assert_eq!(meta.trackers.len(), 0);
    }

    #[test]
    fn broken_fields_are_rejected() {
        let info = |piece: i64, pieces: usize, length: i64| {
            bytes(&B::D(vec![(
                "info",
                B::D(vec![
                    ("name", B::S("x")),
                    ("piece length", B::I(piece)),
                    ("pieces", B::Raw(vec![1; pieces])),
                    ("length", B::I(length)),
                ]),
            )]))
        };
        let limits = ReadLimits::default();
        assert!(read(&info(16_384, 20, 10), &limits).is_ok());
        for (data, why) in [
            (info(1_024, 20, 10), "small piece"),
            (info(16_384, 40, 10), "too many hashes"),
            (info(16_384, 19, 10), "odd hash bytes"),
            (info(16_384, 20, -1), "negative size"),
            (info(16_384, 20, 0), "empty"),
            (b"d4:infoi1ee".to_vec(), "info not a dict"),
            (b"le".to_vec(), "not a dict"),
            (b"d4:info".to_vec(), "cut short"),
            (b"d1:ai1ee  ".to_vec(), "trailing"),
        ] {
            assert!(read(&data, &limits).is_err(), "{why}");
        }
        let deep = format!("d1:a{}{}e", "l".repeat(200), "e".repeat(200));
        assert!(read(deep.as_bytes(), &limits).is_err());
        let tight = ReadLimits {
            max_tokens: 3,
            ..limits
        };
        assert!(read(&info(16_384, 20, 10), &tight).is_err());
        let small = ReadLimits {
            max_bytes: 10,
            ..limits
        };
        assert!(read(&info(16_384, 20, 10), &small).is_err());
    }

    #[test]
    fn rewriting_trackers_keeps_the_info_dictionary() {
        let data = bytes(&multi(vec![]));
        let before = read(&data, &ReadLimits::default()).unwrap();
        let trackers = vec![vec!["udp://new.example:1".to_owned()], vec![]];
        let seeds = vec!["https://a/".to_owned(), "https://b/".to_owned()];
        let out = rewrite(
            &data,
            &Rewrite {
                trackers: &trackers,
                web_seeds: &seeds,
            },
        )
        .unwrap();
        assert_eq!(info_bytes(&out).unwrap(), info_bytes(&data).unwrap());
        let after = read(&out, &ReadLimits::default()).unwrap();
        assert_eq!(after.hash, before.hash);
        assert_eq!(after.trackers, [["udp://new.example:1"]]);
        assert_eq!(after.web_seeds, seeds);
        assert_eq!(after.comment, before.comment);
        let bare = rewrite(
            &data,
            &Rewrite {
                trackers: &[],
                web_seeds: &[],
            },
        )
        .unwrap();
        let bare = read(&bare, &ReadLimits::default()).unwrap();
        assert!(bare.trackers.is_empty() && bare.web_seeds.is_empty());
    }

    #[test]
    fn random_input_never_panics() {
        let good = bytes(&multi(vec![]));
        let mut seed: u32 = 99;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize
        };
        for _ in 0..5_000 {
            let mut data = good.clone();
            for _ in 0..=(next() % 6) {
                let at = next() % data.len();
                match next() % 3 {
                    0 => data[at] = u8::try_from(next() % 256).unwrap_or(0),
                    1 => {
                        data.remove(at);
                    }
                    _ => data.truncate(at),
                }
                if data.is_empty() {
                    break;
                }
            }
            let _ = read(&data, &ReadLimits::default());
            let _ = rewrite(
                &data,
                &Rewrite {
                    trackers: &[],
                    web_seeds: &[],
                },
            );
        }
        for _ in 0..2_000 {
            let len = next() % 64;
            let data: Vec<u8> = (0..len).map(|_| b"dli0e:123456789xe"[next() % 17]).collect();
            let _ = read(&data, &ReadLimits::default());
        }
    }
}
