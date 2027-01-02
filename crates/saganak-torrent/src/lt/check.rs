//! Whether what is remembered of a torrent's pieces still holds, from a look at its files.

use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use sha1::{Digest as _, Sha1};

use super::disk::{FileError, Seen, Shared};
use crate::storage::{FileBackend, StorageNote, TorrentPlacement, name_in_use, space_problem};

/// So many files have one of their pieces compared, and so many pieces more are, as far as `MOST_READ` goes.
const FILES: usize = 32;
const MORE: usize = 8;
const MOST_READ: u64 = 64 * 1024 * 1024;
const HASH: usize = 20;
/// File times are only so exact.
const SLACK: Duration = Duration::from_secs(2);

pub(super) enum Answer {
    Right,
    /// Every piece has to be read.
    CheckAll,
    Unreachable(FileError),
}

/// A wanted file as it is on the disk.
struct Here {
    file: u32,
    /// Where it is in the torrent.
    start: u64,
    size: u64,
    len: Option<u64>,
    modified: i64,
}

fn has(have: &[u8], piece: u32) -> bool {
    have.get(piece as usize / 8)
        .is_some_and(|byte| byte & (0x80 >> (piece % 8)) != 0)
}

fn wanted(p: &TorrentPlacement, seen: &Seen) -> Vec<Here> {
    let wanted = p
        .wanted
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    wanted
        .into_iter()
        .filter_map(|file| {
            let (start, size) = seen.file(file)?;
            let on_disk = p.backend.len_and_modified(&name_in_use(p, file)?).ok();
            Some(Here {
                file,
                start,
                size,
                len: on_disk.map(|(len, _)| len),
                modified: on_disk.map_or(0, |(_, at)| at),
            })
        })
        .collect()
}

/// The folder may not be made yet, but the disk it is going to be on is there.
fn reachable(backend: &dyn FileBackend) -> bool {
    backend
        .local_root()
        .is_none_or(|root| root.ancestors().filter(|a| !a.as_os_str().is_empty()).any(Path::exists))
}

pub(super) fn look(shared: &Shared, seen: &Seen, resumed: bool, have: &[u8]) -> Answer {
    // A magnet's metadata is looked up without files.
    let Some(p) = shared.registry.get(&seen.key) else {
        return Answer::Right;
    };
    if !reachable(p.backend.as_ref()) {
        shared.registry.notes.push(seen.key, StorageNote::Gone);
        return Answer::Unreachable((0, io::ErrorKind::NotFound.into()));
    }
    let files = wanted(&p, seen);
    let right = if !resumed {
        false
    } else if have.is_empty() {
        !anything(shared, seen, &p, &files)
    } else {
        long_enough(seen, have, &files) && samples_match(shared, seen, have, &files, &p)
    };
    if !right {
        // No piece of an empty file is ever written.
        for here in files.iter().filter(|f| f.size == 0) {
            let _ = shared.fit(seen, here.file);
        }
        return Answer::CheckAll;
    }
    for here in &files {
        if let Err(e) = shared.fit(seen, here.file) {
            let Some(note) = space_problem(&e.1) else {
                return Answer::Unreachable(e);
            };
            // The first block that finds no room waits for it, and the app hears of it now.
            shared.registry.notes.push(seen.key, note);
            break;
        }
    }
    Answer::Right
}

/// Whether there is something nobody remembers.
fn anything(shared: &Shared, seen: &Seen, p: &TorrentPlacement, files: &[Here]) -> bool {
    let count = u32::try_from(p.paths.len()).unwrap_or(u32::MAX);
    files.iter().any(|f| f.len.is_some_and(|len| len > 0))
        || (0..count).any(|file| {
            let real = p.paths.get(file as usize).is_some_and(Option::is_some);
            real && files.iter().all(|f| f.file != file) && !shared.registry.nowhere(&seen.key, p, file)
        })
}

/// The pieces that are here of a file, first and last.
fn pieces_of(seen: &Seen, have: &[u8], here: &Here) -> Option<(u32, u32)> {
    if here.size == 0 {
        return None;
    }
    let piece = |at: u64| u32::try_from(at / u64::from(seen.layout.piece_len.max(1))).unwrap_or(u32::MAX);
    let (first, last) = (piece(here.start), piece(here.start + here.size - 1));
    let first_here = (first..=last).find(|i| has(have, *i))?;
    let last_here = (first..=last).rev().find(|i| has(have, *i))?;
    Some((first_here, last_here))
}

fn long_enough(seen: &Seen, have: &[u8], files: &[Here]) -> bool {
    files.iter().all(|here| {
        pieces_of(seen, have, here).is_none_or(|(_, last)| {
            let end = seen.start(last) + u64::from(seen.piece_len(last));
            let needed = (end - here.start).min(here.size);
            here.len.is_some_and(|len| len >= needed)
        })
    })
}

/// Files nobody wants that something else has the name of, though pieces of them are said to be here. An older version
/// may have left those under that name, where nobody looks for them.
fn elsewhere(shared: &Shared, seen: &Seen, have: &[u8], p: &TorrentPlacement) -> Vec<Here> {
    let count = u32::try_from(p.paths.len()).unwrap_or(u32::MAX);
    let files = (0..count).filter_map(|file| {
        let (start, size) = seen.file(file)?;
        Some(Here {
            file,
            start,
            size,
            len: None,
            modified: 0,
        })
    });
    files
        .filter(|f| pieces_of(seen, have, f).is_some() && shared.registry.elsewhere(&seen.key, p, f.file))
        .collect()
}

fn samples_match(shared: &Shared, seen: &Seen, have: &[u8], files: &[Here], p: &TorrentPlacement) -> bool {
    let Some(expected) = shared.expected(&seen.key) else {
        return true;
    };
    let matches = |piece: u32| {
        let mut data = vec![0; seen.piece_len(piece) as usize];
        let at = piece as usize * HASH;
        shared.read_span(seen, seen.start(piece), &mut data).is_ok()
            && expected.hashes.get(at..at + HASH) == Some(Sha1::digest(&data).as_slice())
    };
    let count = u32::try_from(have.len() * 8).unwrap_or(u32::MAX);
    let all: Vec<u32> = (0..count).filter(|i| has(have, *i)).collect();
    let firsts = files
        .iter()
        .filter_map(|f| pieces_of(seen, have, f))
        .map(|(first, _)| first);
    let spread = (0..all.len().min(MORE)).map(|i| all[i * all.len() / all.len().min(MORE)]);
    let mut some: Vec<u32> = firsts.take(FILES).chain(spread).collect();
    some.sort_unstable();
    some.dedup();
    let most = usize::try_from(MOST_READ / u64::from(seen.layout.piece_len.max(1))).unwrap_or(usize::MAX);
    if !some.into_iter().take(most.max(1)).all(matches) {
        return false;
    }
    let since = expected.doubted_since.and_then(millis);
    let changed = files.iter().filter(|f| since.is_some_and(|at| f.modified >= at));
    let mut doubted: Vec<u32> = changed
        .chain(&elsewhere(shared, seen, have, p))
        .filter_map(|f| pieces_of(seen, have, f))
        .flat_map(|(first, last)| (first..=last).filter(|i| has(have, *i)))
        .collect();
    doubted.sort_unstable();
    doubted.dedup();
    doubted.into_iter().all(matches)
}

fn millis(at: SystemTime) -> Option<i64> {
    let at = at.checked_sub(SLACK)?.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    i64::try_from(at.as_millis()).ok()
}
