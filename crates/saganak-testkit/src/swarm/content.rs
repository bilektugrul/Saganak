//! Files with known bytes and the torrent that describes them.

use std::path::PathBuf;

use sha1::{Digest, Sha1};

use super::bencode::{bytes, int};

/// The torrent's name; librqbit puts the files in a folder of this name when there are two or more.
pub const NAME: &str = "content";

pub struct Content {
    pub dir: saganak_tempdir::TempDir,
    pub files: Vec<(String, u64)>,
    pub piece_length: u32,
    pub torrent: Vec<u8>,
    pub info_hash: [u8; 20],
}

impl Content {
    /// Where a file of the torrent is on disk.
    pub fn path(&self, name: &str) -> PathBuf {
        layout(self.dir.path(), self.files.len()).join(name)
    }

    /// The bytes a file holds.
    pub fn bytes_of(&self, index: usize) -> Vec<u8> {
        file_bytes(index, self.files[index].1)
    }
}

/// The same bytes every time for a file at an index.
pub fn file_bytes(index: usize, len: u64) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64 ^ (index as u64 + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

/// Writes the files to a new temporary folder and builds a multi-file torrent of them.
pub fn make_content(files: &[(&str, u64)], piece_length: u32, trackers: &[String]) -> Content {
    let dir = saganak_tempdir::tempdir().expect("a temporary folder");
    let root = layout(dir.path(), files.len());
    let mut all = Vec::new();
    for (i, (name, len)) in files.iter().enumerate() {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().expect("a parent folder")).expect("create the folder");
        let data = file_bytes(i, *len);
        std::fs::write(&path, &data).expect("write a file");
        all.extend_from_slice(&data);
    }
    let pieces: Vec<u8> = all
        .chunks(piece_length as usize)
        .flat_map(|piece| Sha1::digest(piece).to_vec())
        .collect();
    let info = info_dict(files, piece_length, &pieces);
    let info_hash: [u8; 20] = Sha1::digest(&info).into();
    let mut torrent = b"d".to_vec();
    if let Some(first) = trackers.first() {
        bytes(&mut torrent, b"announce");
        bytes(&mut torrent, first.as_bytes());
        bytes(&mut torrent, b"announce-list");
        torrent.push(b'l');
        for t in trackers {
            torrent.push(b'l');
            bytes(&mut torrent, t.as_bytes());
            torrent.push(b'e');
        }
        torrent.push(b'e');
    }
    bytes(&mut torrent, b"info");
    torrent.extend_from_slice(&info);
    torrent.push(b'e');
    Content {
        dir,
        files: files.iter().map(|(n, l)| ((*n).to_owned(), *l)).collect(),
        piece_length,
        torrent,
        info_hash,
    }
}

fn info_dict(files: &[(&str, u64)], piece_length: u32, pieces: &[u8]) -> Vec<u8> {
    let mut out = b"d".to_vec();
    bytes(&mut out, b"files");
    out.push(b'l');
    for (name, len) in files {
        out.push(b'd');
        bytes(&mut out, b"length");
        int(&mut out, i64::try_from(*len).expect("a file size"));
        bytes(&mut out, b"path");
        out.push(b'l');
        for part in name.split('/') {
            bytes(&mut out, part.as_bytes());
        }
        out.extend_from_slice(b"ee");
    }
    out.push(b'e');
    bytes(&mut out, b"name");
    bytes(&mut out, NAME.as_bytes());
    bytes(&mut out, b"piece length");
    int(&mut out, i64::from(piece_length));
    bytes(&mut out, b"pieces");
    bytes(&mut out, pieces);
    out.push(b'e');
    out
}

/// The folder librqbit keeps a torrent's files in under its output folder: a name folder only for two or more files.
pub fn layout(output: &std::path::Path, files: usize) -> PathBuf {
    if files < 2 {
        output.to_owned()
    } else {
        output.join(NAME)
    }
}

/// The info hash in the form magnet links and trackers print it.
/// The same torrent marked private, which gives it another info hash.
pub fn made_private(torrent: &[u8]) -> Vec<u8> {
    let key = b"6:pieces";
    let at = torrent.windows(key.len()).position(|w| w == key).expect("pieces") + key.len();
    let colon = at + torrent[at..].iter().position(|b| *b == b':').expect("a length");
    let len: usize = std::str::from_utf8(&torrent[at..colon])
        .ok()
        .and_then(|n| n.parse().ok())
        .expect("a number");
    let end = colon + 1 + len;
    [&torrent[..end], b"7:privatei1e", &torrent[end..]].concat()
}

pub fn hex(hash: &[u8; 20]) -> String {
    use std::fmt::Write as _;
    hash.iter().fold(String::with_capacity(40), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}
