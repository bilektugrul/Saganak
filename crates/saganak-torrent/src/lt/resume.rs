//! What is remembered of a torrent between runs: a map of its pieces, the same file as ever, and the blocks of the
//! pieces that aren't complete.

use std::io;
use std::path::{Path, PathBuf};

use saganak_domain::bencode::{self, Value, put_bytes};
use sha1::{Digest as _, Sha1};

use crate::bitv::{bitv, hex, kept};
use crate::status::HashKey;

/// Pieces are at most a gigabyte.
const MOST_BLOCKS: u32 = 65_536;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Unfinished {
    pub piece: u32,
    /// The blocks that are here, the first in the highest bit.
    pub blocks: Vec<u8>,
    pub count: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Remembered {
    /// Empty when nobody knows.
    pub have: Vec<u8>,
    pub unfinished: Vec<Unfinished>,
}

pub(crate) struct Memory {
    maps: PathBuf,
    blocks: PathBuf,
}

impl Memory {
    pub(crate) fn new(data_dir: &Path) -> Self {
        let torrent = data_dir.join("torrent");
        Self {
            maps: torrent.join("session"),
            blocks: torrent.join("lt"),
        }
    }

    fn resume(&self, key: &HashKey) -> PathBuf {
        self.blocks.join(format!("{}.resume", hex(key)))
    }

    /// A map of the wrong length is worth nothing; blocks only count beside the very map they were written with.
    pub(crate) fn read(&self, key: &HashKey, pieces: u32) -> Remembered {
        let have = std::fs::read(bitv(&self.maps, key)).unwrap_or_default();
        if have.len() != pieces.div_ceil(8) as usize {
            return Remembered::default();
        }
        let unfinished = std::fs::read(self.resume(key))
            .ok()
            .and_then(|b| blocks(&b, &have))
            .unwrap_or_default();
        Remembered { have, unfinished }
    }

    /// When the map was written.
    pub(crate) fn written_at(&self, key: &HashKey) -> Option<std::time::SystemTime> {
        std::fs::metadata(bitv(&self.maps, key)).ok()?.modified().ok()
    }

    pub(crate) fn write(&self, key: &HashKey, now: &Remembered) -> io::Result<()> {
        std::fs::create_dir_all(&self.maps)?;
        if now.unfinished.is_empty() {
            gone(&self.resume(key))?;
        } else {
            std::fs::create_dir_all(&self.blocks)?;
            replace(&self.resume(key), &written(now))?;
        }
        replace(&bitv(&self.maps, key), &now.have)
    }

    pub(crate) fn forget(&self, key: &HashKey) -> io::Result<()> {
        gone(&self.resume(key))?;
        // The copy 0.9.0 left would come back as the map.
        gone(&kept(&self.maps, key))?;
        gone(&bitv(&self.maps, key))
    }
}

/// Forgets which pieces of a torrent are here, for one that isn't in the engine.
pub fn forget_map(data_dir: &Path, key: &HashKey) {
    let _ = Memory::new(data_dir).forget(key);
}

fn gone(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub(super) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    std::fs::write(&new, bytes)?;
    std::fs::rename(new, path)
}

fn written(now: &Remembered) -> Vec<u8> {
    let mut out = b"d4:have".to_vec();
    put_bytes(&mut out, &Sha1::digest(&now.have));
    out.extend_from_slice(b"6:piecesl");
    for u in &now.unfinished {
        out.extend_from_slice(b"d6:blocks");
        put_bytes(&mut out, &u.blocks);
        out.extend_from_slice(format!("5:counti{}e5:piecei{}ee", u.count, u.piece).as_bytes());
    }
    out.extend_from_slice(b"ee");
    out
}

/// The blocks written beside `have`; whatever doesn't fit it is left out.
fn blocks(bytes: &[u8], have: &[u8]) -> Option<Vec<Unfinished>> {
    let root = bencode::parse(bytes, 4, 2_000_000).ok()?;
    if root.get("have")?.bytes()? != Sha1::digest(have).as_slice() {
        return None;
    }
    let entry = |value: &Value<'_>| {
        let piece = u32::try_from(value.get("piece")?.int()?).ok()?;
        let count = u32::try_from(value.get("count")?.int()?).ok()?;
        let blocks = value.get("blocks")?.bytes()?;
        let missing = have.get(piece as usize / 8)? & (0x80 >> (piece % 8)) == 0;
        let fits = (1..=MOST_BLOCKS).contains(&count) && blocks.len() == count.div_ceil(8) as usize;
        (missing && fits).then(|| Unfinished {
            piece,
            blocks: blocks.to_vec(),
            count,
        })
    };
    Some(root.get("pieces")?.list()?.iter().filter_map(entry).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: HashKey = [7; 20];

    fn remembered() -> Remembered {
        Remembered {
            have: vec![0b1010_0000, 0],
            unfinished: vec![
                Unfinished {
                    piece: 1,
                    blocks: vec![0b1100_0000, 0b1000_0000],
                    count: 9,
                },
                Unfinished {
                    piece: 9,
                    blocks: vec![0b0100_0000],
                    count: 4,
                },
            ],
        }
    }

    #[test]
    fn what_was_written_comes_back() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let memory = Memory::new(dir.path());
        assert_eq!(memory.read(&KEY, 10), Remembered::default());
        memory.write(&KEY, &remembered()).unwrap();
        assert_eq!(memory.read(&KEY, 10), remembered());
        assert_eq!(memory.read(&KEY, 17), Remembered::default(), "another number of pieces");

        let whole = Remembered {
            unfinished: Vec::new(),
            ..remembered()
        };
        memory.write(&KEY, &whole).unwrap();
        assert_eq!(memory.read(&KEY, 10), whole);
        memory.forget(&KEY).unwrap();
        memory.forget(&KEY).unwrap();
        assert_eq!(memory.read(&KEY, 10), Remembered::default());
    }

    #[test]
    fn blocks_only_count_beside_their_own_map() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let memory = Memory::new(dir.path());
        memory.write(&KEY, &remembered()).unwrap();
        std::fs::write(bitv(&memory.maps, &KEY), [0b1110_0000, 0]).unwrap();
        let read = memory.read(&KEY, 10);
        assert_eq!((read.have[0], read.unfinished.len()), (0b1110_0000, 0));
    }

    #[test]
    fn damaged_blocks_are_left_out() {
        let have = remembered().have;
        let with = |change: fn(&mut Unfinished)| {
            let mut now = remembered();
            change(&mut now.unfinished[0]);
            blocks(&written(&now), &have).unwrap().len()
        };
        assert_eq!(with(|_| {}), 2);
        assert_eq!(with(|u| u.piece = 0), 1, "a piece that is here");
        assert_eq!(with(|u| u.piece = 16), 1, "a piece that isn't in the torrent");
        assert_eq!(with(|u| u.count = 17), 1, "more blocks than bits");
        assert_eq!(with(|u| (u.count, u.blocks) = (0, Vec::new())), 1);
        assert!(blocks(b"d4:have", &have).is_none());
    }
}
