//! Reading and writing a torrent's files wherever their data is now.

use std::collections::BTreeSet;
use std::fs::File;
use std::io;
use std::sync::{Arc, PoisonError};

use saganak_domain::torrent::{FileDone, FileReceipt};

use super::{OpenMode, StorageNote, StorageRegistry, TorrentPlacement};
use crate::status::HashKey;

fn is_wanted(p: &TorrentPlacement, file: u32) -> bool {
    p.paths.get(file as usize).is_some_and(Option::is_some)
        && p.wanted.read().unwrap_or_else(PoisonError::into_inner).contains(&file)
}

fn is_finished(p: &TorrentPlacement, file: u32) -> bool {
    let files = p.files.lock().unwrap_or_else(PoisonError::into_inner);
    files.done.get(file as usize) == Some(&FileDone::Done)
}

impl StorageRegistry {
    /// Whether a file nobody wants has its data in its own place, as one does that was deselected halfway.
    fn in_place(&self, key: &HashKey, p: &TorrentPlacement, file: u32) -> bool {
        let Some(rel) = p.paths.get(file as usize).and_then(Option::as_ref) else {
            return false;
        };
        let mut here = self.here.lock().unwrap_or_else(PoisonError::into_inner);
        *here.entry((*key, file)).or_insert_with(|| {
            let backend = p.backend.as_ref();
            is_finished(p, file)
                || if p.part_ext {
                    backend.exists(&super::part_name(rel))
                } else {
                    // Without a working name it may be somebody else's file.
                    p.use_existing && backend.exists(rel)
                }
        })
    }

    /// Whether the file's own place is where its data belongs, and not the parts folder.
    fn at_home(&self, key: &HashKey, p: &TorrentPlacement, file: u32) -> bool {
        is_wanted(p, file) || self.in_place(key, p, file)
    }

    /// Changes which files are wanted. Those selected now first take over what the parts folder kept for them.
    ///
    /// # Errors
    /// Something couldn't be moved to its place; the selection stays as it was.
    pub(crate) fn select(&self, key: &HashKey, wanted: &BTreeSet<u32>) -> io::Result<()> {
        let Some(p) = self.get(key) else {
            return Ok(());
        };
        let mut current = p.wanted.write().unwrap_or_else(PoisonError::into_inner);
        for &file in wanted.difference(&current) {
            self.take_over_parts(*key, &p, file)?;
        }
        let mut here = self.here.lock().unwrap_or_else(PoisonError::into_inner);
        for &file in current.difference(wanted) {
            if let Some(rel) = p.paths.get(file as usize).and_then(Option::as_ref) {
                let backend = p.backend.as_ref();
                let done = if is_finished(&p, file) {
                    FileDone::Done
                } else {
                    FileDone::NotDone
                };
                let name = super::current_name(rel, done, p.part_ext, backend);
                here.insert((*key, file), backend.exists(&name));
            }
        }
        drop(here);
        current.clone_from(wanted);
        Ok(())
    }

    /// # Errors
    /// The file is missing, ends before the buffer is full, or reading failed.
    pub(crate) fn read_at(
        &self,
        key: &HashKey,
        p: &TorrentPlacement,
        file: u32,
        offset: u64,
        buf: &mut [u8],
    ) -> io::Result<()> {
        if self.at_home(key, p, file) {
            let handle = self.handle(key, p, file, false)?;
            return p.backend.read(&handle, buf, offset);
        }
        p.parts.read(file, offset, buf);
        Ok(())
    }

    /// # Errors
    /// The disk is full or gone, or writing failed.
    pub(crate) fn write_at(
        &self,
        key: &HashKey,
        p: &TorrentPlacement,
        file: u32,
        offset: u64,
        buf: &[u8],
    ) -> io::Result<()> {
        if self.at_home(key, p, file) {
            let handle = self.handle(key, p, file, true)?;
            return p.backend.write(&handle, buf, offset);
        }
        p.parts.write(file, offset, buf)
    }

    /// Gives a wanted file its length, and its room when that is taken beforehand.
    ///
    /// # Errors
    /// The disk is full or gone, or the file can't be written.
    pub(crate) fn fit(&self, key: &HashKey, p: &TorrentPlacement, file: u32, length: u64) -> io::Result<()> {
        if !is_wanted(p, file) || is_finished(p, file) && self.handle(key, p, file, false)?.metadata()?.len() >= length
        {
            return Ok(());
        }
        let handle = self.handle(key, p, file, true)?;
        if handle.metadata()?.len() < length {
            if p.preallocate {
                use fs4::fs_std::FileExt as _;
                if handle.allocate(length).is_err() {
                    handle.set_len(length)?;
                }
            } else {
                handle.set_len(length)?;
            }
        }
        Ok(())
    }

    /// The file's handle: read-only once it is finished. A finished file is written again only when a check found it
    /// damaged.
    fn handle(&self, key: &HashKey, p: &TorrentPlacement, file: u32, write: bool) -> io::Result<Arc<File>> {
        let Some(path) = p.paths.get(file as usize).and_then(Option::as_ref) else {
            return Err(io::Error::other("no such file"));
        };
        let mut finished = is_finished(p, file);
        if finished && write {
            self.reopen_file(key, p, file)?;
            finished = false;
        }
        let mode = if finished { OpenMode::Read } else { OpenMode::Create };
        self.handles.get((*key, file as usize, !finished), || {
            let backend = p.backend.as_ref();
            let path = if finished || !p.part_ext {
                path.clone()
            } else if p.use_existing {
                super::current_name(path, FileDone::NotDone, true, backend)
            } else {
                super::part_name(path)
            };
            let created = !backend.exists(&path);
            let opened = backend.open(&path, mode)?;
            if created {
                if !p.preallocate {
                    saganak_engine::mark_sparse(&opened);
                }
                let receipt = FileReceipt {
                    index: file,
                    created_ms: backend.created(&path).unwrap_or(0),
                };
                self.notes.push(*key, StorageNote::Created(receipt));
            }
            Ok(opened)
        })
    }
}
