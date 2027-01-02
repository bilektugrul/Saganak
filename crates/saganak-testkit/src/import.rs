//! Invented data of other download managers, in the form their own files have.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::swarm::{Content, NAME, bencode, hex};

/// The entries of a torrent's resume file, each one encoded already.
#[derive(Clone, Default)]
pub struct Resume(BTreeMap<String, Vec<u8>>);

impl Resume {
    /// What is always there for the content, with its files in `folder`.
    pub fn of(content: &Content, folder: &Path) -> Self {
        let folder = written(folder);
        Self::default()
            .bytes("info-hash", &content.info_hash)
            .int("file-version", 2)
            .text("name", NAME)
            .text("save_path", &folder)
            .text("qBt-savePath", &folder)
    }

    fn put(mut self, key: &str, write: impl FnOnce(&mut Vec<u8>)) -> Self {
        let mut value = Vec::new();
        write(&mut value);
        self.0.insert(key.to_owned(), value);
        self
    }

    #[must_use]
    pub fn bytes(self, key: &str, value: &[u8]) -> Self {
        self.put(key, |out| bencode::bytes(out, value))
    }

    #[must_use]
    pub fn text(self, key: &str, value: &str) -> Self {
        self.bytes(key, value.as_bytes())
    }

    #[must_use]
    pub fn int(self, key: &str, value: i64) -> Self {
        self.put(key, |out| bencode::int(out, value))
    }

    #[must_use]
    pub fn ints(self, key: &str, values: &[i64]) -> Self {
        self.put(key, |out| {
            out.push(b'l');
            for value in values {
                bencode::int(out, *value);
            }
            out.push(b'e');
        })
    }

    #[must_use]
    pub fn texts(self, key: &str, values: &[&str]) -> Self {
        self.put(key, |out| texts(out, values))
    }

    /// A list of lists, as trackers are kept.
    #[must_use]
    pub fn tiers(self, key: &str, tiers: &[&[&str]]) -> Self {
        self.put(key, |out| {
            out.push(b'l');
            for tier in tiers {
                texts(out, tier);
            }
            out.push(b'e');
        })
    }

    /// Which pieces are there.
    #[must_use]
    pub fn have(self, pieces: &[bool]) -> Self {
        let pack = |eight: &[bool]| {
            let bits = eight.iter().enumerate();
            bits.fold(0_u8, |out, (i, there)| out | (u8::from(*there) << (7 - i)))
        };
        let map: Vec<u8> = pieces.chunks(8).map(pack).collect();
        self.bytes("pieces", &map)
    }

    pub fn encoded(&self) -> Vec<u8> {
        let mut out = b"d".to_vec();
        for (key, value) in &self.0 {
            bencode::bytes(&mut out, key.as_bytes());
            out.extend_from_slice(value);
        }
        out.push(b'e');
        out
    }
}

fn texts(out: &mut Vec<u8>, values: &[&str]) {
    out.push(b'l');
    for value in values {
        bencode::bytes(out, value.as_bytes());
    }
    out.push(b'e');
}

/// The path as qBittorrent writes it, with `/` on every system.
pub fn written(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A portable copy of qBittorrent.
pub struct QbProfile {
    pub base: PathBuf,
}

impl QbProfile {
    pub fn new(root: &Path) -> Self {
        let base = root.join("qBittorrent");
        fs::create_dir_all(base.join("config")).expect("the settings folder");
        fs::create_dir_all(base.join("data").join("BT_backup")).expect("the torrents folder");
        Self { base }
    }

    /// The settings file; `_new` after its name for one that was being written.
    pub fn ini(&self, newer: bool) -> PathBuf {
        let ending = if cfg!(any(windows, target_os = "macos")) {
            "ini"
        } else {
            "conf"
        };
        let name = if newer { "qBittorrent_new" } else { "qBittorrent" };
        self.base.join("config").join(format!("{name}.{ending}"))
    }

    pub fn backup(&self, name: &str) -> PathBuf {
        self.base.join("data").join("BT_backup").join(name)
    }

    /// Adds a torrent under its hash.
    pub fn add(&self, content: &Content, resume: &Resume) {
        let key = hex(&content.info_hash);
        fs::write(self.backup(&format!("{key}.torrent")), &content.torrent).expect("the torrent file");
        fs::write(self.backup(&format!("{key}.fastresume")), resume.encoded()).expect("the resume file");
    }
}
