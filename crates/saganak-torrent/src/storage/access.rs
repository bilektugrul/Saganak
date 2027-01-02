//! Reading and writing a torrent's files wherever their data is now.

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
        if is_wanted(p, file) {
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
        if is_wanted(p, file) {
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
