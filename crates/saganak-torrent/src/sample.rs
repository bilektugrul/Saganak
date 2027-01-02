//! Whether files that are on the disk already are really a torrent's, from a few of its pieces.

use std::fs::File;

use saganak_domain::bencode::{self, Value};
use saganak_domain::torrent::{RelPath, TorrentMeta};
use sha1::{Digest as _, Sha1};

use crate::TorrentError;
use crate::storage::{FileBackend, OpenMode};

/// How many pieces are compared at most.
const ENOUGH: usize = 16;
/// How many places are looked at for them when it isn't known which pieces are there.
const PLACES: usize = 64;
const MOST_READ: u64 = 256 * 1024 * 1024;
const HASH: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub tried: u32,
    pub matched: u32,
}

impl Sample {
    /// Whether the files look like the torrent's. Without a map of what is there (`mapped`) unfinished pieces don't
    /// match either, so one that does is enough.
    pub const fn fits(self, mapped: bool) -> bool {
        self.tried == 0
            || if mapped {
                self.matched * 2 >= self.tried
            } else {
                self.matched > 0
            }
    }
}

enum Piece {
    Whole(Vec<u8>),
    /// A file of it ends too early or is missing; `data` when something other than zeros is there.
    Cut {
        data: bool,
    },
}

struct Pieces<'a> {
    meta: &'a TorrentMeta,
    now: &'a [Option<RelPath>],
    backend: &'a dyn FileBackend,
    /// Neighbouring pieces are mostly in the same file.
    open: Option<(usize, Option<(File, u64)>)>,
}

impl Pieces<'_> {
    fn file(&mut self, index: usize) -> Option<&(File, u64)> {
        if self.open.as_ref().is_none_or(|(at, _)| *at != index) {
            let path = self.now.get(index).and_then(Option::as_ref);
            let file = path.and_then(|p| {
                let file = self.backend.open(p, OpenMode::Read).ok()?;
                let len = file.metadata().ok()?.len();
                Some((file, len))
            });
            self.open = Some((index, file));
        }
        self.open.as_ref()?.1.as_ref()
    }

    fn read(&mut self, index: u64) -> Piece {
        let meta = self.meta;
        let start = index * u64::from(meta.piece_length);
        let end = (start + u64::from(meta.piece_length)).min(meta.total);
        let mut piece = vec![0; usize::try_from(end - start).unwrap_or(0)];
        let mut whole = true;
        let first = meta.files.partition_point(|f| f.offset + f.size <= start);
        for (at, file) in meta.files.iter().enumerate().skip(first) {
            if file.offset >= end {
                break;
            }
            if file.padding || file.size == 0 {
                continue;
            }
            let (from, to) = (file.offset.max(start), (file.offset + file.size).min(end));
            let (begin, wanted) = (from - file.offset, to - from);
            let backend = self.backend;
            let here = self.file(at).map_or(0, |(file, len)| {
                let here = len.saturating_sub(begin).min(wanted);
                let to = usize::try_from(from - start).unwrap_or(0);
                let part = &mut piece[to..to + usize::try_from(here).unwrap_or(0)];
                if backend.read(file, part, begin).is_ok() {
                    here
                } else {
                    part.fill(0);
                    0
                }
            });
            whole &= here == wanted;
        }
        if whole {
            Piece::Whole(piece)
        } else {
            Piece::Cut {
                data: piece.iter().any(|b| *b != 0),
            }
        }
    }

    /// Pieces of files that are there, as far as their names tell.
    fn present(&self) -> Vec<u32> {
        let mut missing = vec![false; self.meta.pieces as usize];
        let size = u64::from(self.meta.piece_length);
        for (i, file) in self.meta.files.iter().enumerate() {
            let here = || {
                let path = self.now.get(i).and_then(Option::as_ref);
                path.is_some_and(|p| self.backend.exists(p))
            };
            if file.padding || file.size == 0 || here() {
                continue;
            }
            let first = usize::try_from(file.offset / size).unwrap_or(usize::MAX);
            let last = usize::try_from((file.offset + file.size - 1) / size).unwrap_or(0);
            if let Some(pieces) = missing.get_mut(first..=last) {
                pieces.fill(true);
            }
        }
        (0..self.meta.pieces)
            .zip(missing)
            .filter_map(|(i, missing)| (!missing).then_some(i))
            .collect()
    }
}

fn mapped(have: &[u8], pieces: u32) -> Vec<u32> {
    let set = |i: &u32| {
        have.get(*i as usize / 8)
            .is_some_and(|byte| byte & (0x80 >> (i % 8)) != 0)
    };
    (0..pieces).filter(set).collect()
}

fn spread(all: &[u32], most: usize) -> impl Iterator<Item = u32> {
    let count = all.len().min(most);
    (0..count).map(move |i| all[i * all.len() / count])
}

/// The SHA-1 of every piece, one after another.
///
/// # Errors
/// `torrent` isn't a torrent.
pub(crate) fn piece_hashes(torrent: &[u8]) -> Result<&[u8], TorrentError> {
    let info = bencode::parse(crate::meta::info_bytes(torrent)?, 200, 100_000_000)?;
    info.get("pieces")
        .and_then(Value::bytes)
        .ok_or_else(|| TorrentError::Damaged("no pieces".into()))
}

/// Reads a few pieces that should be there and compares them; nothing is written. `now` has the files' names as they
/// are on the disk, `have` the pieces said to be there, one bit each from the highest on.
///
/// # Errors
/// `torrent` isn't a torrent.
pub fn sample(
    torrent: &[u8],
    meta: &TorrentMeta,
    now: &[Option<RelPath>],
    have: Option<&[u8]>,
    backend: &dyn FileBackend,
) -> Result<Sample, TorrentError> {
    let hashes = piece_hashes(torrent)?;
    let mut pieces = Pieces {
        meta,
        now,
        backend,
        open: None,
    };
    let (places, most) = match have {
        Some(have) => (mapped(have, meta.pieces), ENOUGH),
        None => (pieces.present(), PLACES),
    };
    let mut sample = Sample::default();
    let mut read = 0;
    for index in spread(&places, most) {
        if sample.tried as usize >= ENOUGH || read >= MOST_READ {
            break;
        }
        read += u64::from(meta.piece_length);
        let same = match pieces.read(u64::from(index)) {
            Piece::Whole(bytes) => {
                if have.is_none() && bytes.iter().all(|b| *b == 0) {
                    continue;
                }
                let at = index as usize * HASH;
                hashes.get(at..at + HASH) == Some(Sha1::digest(&bytes).as_slice())
            }
            Piece::Cut { data } => {
                if have.is_none() && !data {
                    continue;
                }
                false
            }
        };
        sample.tried += 1;
        sample.matched += u32::from(same);
    }
    Ok(sample)
}

#[cfg(test)]
mod tests {
    use saganak_testkit::swarm::{Content, PIECE, make_content};

    use super::*;
    use crate::meta::{ReadLimits, read};
    use crate::storage::PathBackend;

    struct Case {
        content: Content,
        meta: TorrentMeta,
        backend: PathBackend,
    }

    /// Ten whole pieces in two files.
    fn case() -> Case {
        let content = make_content(
            &[
                ("a.bin", 6 * u64::from(PIECE) + 100),
                ("b.bin", 4 * u64::from(PIECE) - 100),
            ],
            PIECE,
            &[],
        );
        let meta = read(&content.torrent, &ReadLimits::default()).unwrap();
        let backend = PathBackend::new(content.path("a.bin").parent().unwrap().to_owned());
        Case { content, meta, backend }
    }

    impl Case {
        fn sample(&self, have: Option<&[u8]>) -> Sample {
            let now: Vec<Option<RelPath>> = self.meta.files.iter().map(|f| Some(f.path.clone())).collect();
            sample(&self.content.torrent, &self.meta, &now, have, &self.backend).unwrap()
        }

        /// Puts zeros in the place of what comes after the first `kept` bytes of a file.
        fn clear(&self, index: usize, kept: usize) {
            let mut bytes = self.content.bytes_of(index);
            bytes[kept..].fill(0);
            std::fs::write(self.content.path(&self.content.files[index].0), bytes).unwrap();
        }
    }

    #[test]
    fn the_torrents_own_files_match() {
        let case = case();
        let all = Sample { tried: 10, matched: 10 };
        assert_eq!(case.sample(None), all);
        assert_eq!(case.sample(Some(&[0xff, 0xc0])), all);
        assert!(all.fits(true) && all.fits(false));
    }

    #[test]
    fn other_files_dont_match() {
        let case = case();
        for (name, _) in &case.content.files {
            let len = std::fs::metadata(case.content.path(name)).unwrap().len();
            std::fs::write(case.content.path(name), vec![7_u8; usize::try_from(len).unwrap()]).unwrap();
        }
        for have in [None, Some([0xff, 0xc0].as_slice())] {
            let found = case.sample(have);
            assert_eq!(found, Sample { tried: 10, matched: 0 });
            assert!(!found.fits(have.is_some()));
        }
    }

    #[test]
    fn only_pieces_said_to_be_there_are_compared() {
        let case = case();
        case.clear(0, 3 * PIECE as usize);
        case.clear(1, 0);
        assert_eq!(case.sample(Some(&[0b1110_0000, 0])), Sample { tried: 3, matched: 3 });
    }

    #[test]
    fn empty_pieces_say_nothing_without_a_map() {
        let case = case();
        case.clear(0, 3 * PIECE as usize);
        case.clear(1, 0);
        assert_eq!(case.sample(None), Sample { tried: 3, matched: 3 });
        case.clear(0, 0);
        assert_eq!(case.sample(None), Sample::default());
        assert!(Sample::default().fits(false));
    }

    #[test]
    fn a_missing_file_fails_only_the_pieces_it_should_have() {
        let case = case();
        std::fs::remove_file(case.content.path("b.bin")).unwrap();
        assert_eq!(case.sample(None), Sample { tried: 6, matched: 6 });
        let mapped = case.sample(Some(&[0xff, 0xc0]));
        assert_eq!(mapped, Sample { tried: 10, matched: 6 });
        assert!(mapped.fits(true));
    }
}
