//! Giving finished files their real name, and keeping the names on disk and the app's records in step.

use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use saganak_domain::torrent::{FileDone, RelPath, TorrentFiles};

use super::{FileBackend, OpenMode, StorageNote, StorageRegistry, TorrentPlacement};
use crate::status::HashKey;

#[derive(Debug)]
pub enum FinishError {
    /// Another program has the file open.
    Busy,
    /// Another file already has the name.
    Taken,
    NotRegistered,
    Io(io::Error),
}

pub fn part_name(rel: &RelPath) -> RelPath {
    RelPath::from_parts(&[format!("{}.part", rel.as_str())])
}

/// The name the file has on disk right now: what is there wins over what the records say, so a crash between a
/// rename and saving the records does no harm.
pub fn current_name(rel: &RelPath, done: FileDone, part_ext: bool, backend: &dyn FileBackend) -> RelPath {
    if !part_ext {
        return rel.clone();
    }
    let part = part_name(rel);
    let has_part = backend.exists(&part);
    if !has_part && (backend.exists(rel) || done == FileDone::Done) {
        rel.clone()
    } else {
        part
    }
}

fn sharing_violation(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied || (cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33)))
}

fn set_done(p: &TorrentPlacement, file: u32, done: FileDone) {
    let mut files = p.files.lock().unwrap_or_else(PoisonError::into_inner);
    mark(&mut files, p, file, done);
}

fn mark(files: &mut TorrentFiles, p: &TorrentPlacement, file: u32, done: FileDone) {
    let i = file as usize;
    if files.done.len() <= i {
        files.done.resize(p.paths.len().max(i + 1), FileDone::NotDone);
    }
    files.done[i] = done;
}

impl StorageRegistry {
    /// Renames a finished file from its working name to its real one and marks it as from the internet.
    ///
    /// # Errors
    /// The file is open elsewhere, the name is taken, or renaming failed.
    pub fn finish_file(&self, key: &HashKey, file: u32) -> Result<(), FinishError> {
        let p = self.placement(key).ok_or(FinishError::NotRegistered)?;
        let Some(rel) = p.paths.get(file as usize).and_then(Option::as_ref) else {
            return Ok(());
        };
        if !p.part_ext {
            set_done(&p, file, FileDone::Done);
            self.notes.push(*key, StorageNote::Done(file));
            self.release(p.backend.as_ref(), rel);
            return Ok(());
        }
        let part = part_name(rel);
        self.handles.close_file(key, file as usize);
        let backend = p.backend.as_ref();
        match (backend.exists(&part), backend.exists(rel)) {
            (false, true) => {
                set_done(&p, file, FileDone::Done);
                return Ok(());
            }
            (true, true) => {
                set_done(&p, file, FileDone::NamePending);
                self.notes.push(*key, StorageNote::NameTaken(file));
                return Err(FinishError::Taken);
            }
            _ => {}
        }
        let renamed = {
            // Whoever no longer finds the working name sees at once that the file is finished.
            let mut files = p.files.lock().unwrap_or_else(PoisonError::into_inner);
            let renamed = backend.rename(&part, rel);
            if renamed.is_ok() {
                mark(&mut files, &p, file, FileDone::Done);
            }
            renamed
        };
        match renamed {
            Ok(()) => {
                if let Some(root) = backend.local_root() {
                    super::motw::mark_from_internet(&rel.parts().fold(root, |path, part| path.join(part)));
                }
                self.notes.push(*key, StorageNote::Done(file));
                self.release(backend, rel);
                Ok(())
            }
            Err(e) if sharing_violation(&e) => {
                set_done(&p, file, FileDone::NamePending);
                self.notes.push(*key, StorageNote::NamePending(file));
                Err(FinishError::Busy)
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                set_done(&p, file, FileDone::NamePending);
                self.notes.push(*key, StorageNote::NameTaken(file));
                Err(FinishError::Taken)
            }
            Err(e) => Err(FinishError::Io(e)),
        }
    }

    /// Gives a finished file its working name back so missing pieces can be written.
    pub(super) fn reopen_file(&self, key: &HashKey, p: &TorrentPlacement, file: u32) -> io::Result<()> {
        let i = file as usize;
        let mut files = p.files.lock().unwrap_or_else(PoisonError::into_inner);
        if files.done.get(i) != Some(&FileDone::Done) {
            return Ok(());
        }
        self.handles.close_file(key, i);
        if p.part_ext
            && let Some(rel) = p.paths.get(i).and_then(Option::as_ref)
        {
            let part = part_name(rel);
            if p.backend.exists(rel) && !p.backend.exists(&part) {
                p.backend.rename(rel, &part)?;
            }
        }
        files.done[i] = FileDone::NotDone;
        self.notes.push(*key, StorageNote::Reopened(file));
        Ok(())
    }

    /// Finishes every selected file that is complete but still has its working name, and takes back the finished
    /// mark of files whose finished name isn't on disk. Run after a check and while the torrent downloads.
    pub fn reconcile(&self, key: &HashKey, file_progress: &[u64], sizes: &[u64]) {
        let Some(p) = self.placement(key) else { return };
        let wanted: Vec<u32> = p
            .wanted
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .copied()
            .collect();
        for file in wanted {
            let i = file as usize;
            let Some(rel) = p.paths.get(i).and_then(Option::as_ref) else {
                continue;
            };
            let done = p
                .files
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .done
                .get(i)
                .copied()
                .unwrap_or_default();
            let complete = matches!((file_progress.get(i), sizes.get(i)), (Some(have), Some(size)) if have >= size);
            if complete && done != FileDone::Done {
                let _ = self.finish_file(key, file);
            } else if !complete && done == FileDone::Done {
                let on_disk = current_name(rel, done, p.part_ext, p.backend.as_ref());
                if on_disk != *rel || !p.backend.exists(rel) {
                    set_done(&p, file, FileDone::NotDone);
                }
            }
        }
    }

    /// Writing out what is left takes a while on a slow disk, so nobody waits for it.
    fn release(&self, backend: &dyn FileBackend, rel: &RelPath) {
        if !self.release_cache.load(Ordering::Relaxed) || !super::cache::WORKS {
            return;
        }
        if let Ok(file) = backend.open(rel, OpenMode::Read) {
            std::thread::spawn(move || super::cache::release(&file));
        }
    }

    pub(crate) fn placement(&self, key: &HashKey) -> Option<Arc<TorrentPlacement>> {
        self.get(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::PathBackend;

    #[test]
    fn the_name_on_disk_wins() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let b = PathBackend::new(dir.path());
        let rel = RelPath::from_parts(&["a.bin"]);
        assert_eq!(current_name(&rel, FileDone::NotDone, true, &b).as_str(), "a.bin.part");
        assert_eq!(current_name(&rel, FileDone::Done, true, &b).as_str(), "a.bin");
        std::fs::write(dir.path().join("a.bin"), b"x").unwrap();
        assert_eq!(current_name(&rel, FileDone::NotDone, true, &b).as_str(), "a.bin");
        std::fs::write(dir.path().join("a.bin.part"), b"x").unwrap();
        assert_eq!(current_name(&rel, FileDone::Done, true, &b).as_str(), "a.bin.part");
        assert_eq!(current_name(&rel, FileDone::NotDone, false, &b).as_str(), "a.bin");
    }
}
