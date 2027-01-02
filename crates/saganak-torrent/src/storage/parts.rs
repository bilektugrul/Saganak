//! Pieces that cross into files the user didn't select are kept here, never in the download folder, until the
//! torrent is removed or the file is selected after all.

use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use saganak_domain::torrent::RelPath;

use super::{FileBackend, OpenMode};

pub struct Parts {
    dir: PathBuf,
    /// The file used last stays open.
    last: Mutex<Option<(u32, File)>>,
}

impl Parts {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            last: Mutex::new(None),
        }
    }

    fn path(&self, file: u32) -> PathBuf {
        self.dir.join(file.to_string())
    }

    fn last(&self) -> MutexGuard<'_, Option<(u32, File)>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(feature = "libtorrent")]
    pub(super) fn has(&self, file: u32) -> bool {
        self.last().as_ref().is_some_and(|(open, _)| *open == file) || self.path(file).exists()
    }

    pub(super) fn close(&self) {
        *self.last() = None;
    }

    /// # Errors
    /// The parts folder can't be written.
    pub fn write(&self, file: u32, offset: u64, data: &[u8]) -> io::Result<()> {
        let mut last = self.last();
        if let Some((_, handle)) = last.as_ref().filter(|(open, _)| *open == file) {
            return saganak_engine::write_all_at(handle, data, offset);
        }
        std::fs::create_dir_all(&self.dir)?;
        let path = self.path(file);
        let created = !path.exists();
        let handle = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        if created {
            saganak_engine::mark_sparse(&handle);
        }
        let (_, handle) = last.insert((file, handle));
        saganak_engine::write_all_at(handle, data, offset)
    }

    /// Bytes never written read as zeros.
    pub fn read(&self, file: u32, offset: u64, buf: &mut [u8]) {
        buf.fill(0);
        let mut last = self.last();
        if last.as_ref().is_none_or(|(open, _)| *open != file) {
            let Ok(handle) = OpenOptions::new().read(true).write(true).open(self.path(file)) else {
                return;
            };
            *last = Some((file, handle));
        }
        let Some((_, handle)) = last.as_ref() else {
            return;
        };
        let len = handle.metadata().map_or(0, |m| m.len());
        if offset >= len {
            return;
        }
        let have = usize::try_from(len - offset).unwrap_or(usize::MAX).min(buf.len());
        let _ = saganak_engine::read_exact_at(handle, &mut buf[..have], offset);
    }

    /// Moves what was kept for a file that is now selected into its place, then forgets it. A file already in
    /// place is left as it is.
    ///
    /// Returns whether it made the file.
    ///
    /// # Errors
    /// Copying failed; the kept data stays.
    pub fn adopt(&self, file: u32, backend: &dyn FileBackend, rel: &RelPath) -> io::Result<bool> {
        let mut last = self.last();
        *last = None;
        let path = self.path(file);
        let Ok(mut source) = File::open(&path) else {
            return Ok(false);
        };
        let creates = !backend.exists(rel);
        if creates {
            let mut target = backend.open(rel, OpenMode::Create)?;
            saganak_engine::mark_sparse(&target);
            let mut buf = vec![0; 1 << 16];
            loop {
                let n = source.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                target.write_all(&buf[..n])?;
            }
        }
        drop(source);
        std::fs::remove_file(path)?;
        Ok(creates)
    }

    /// Only when the torrent itself is removed.
    pub fn clear(&self) {
        let mut last = self.last();
        *last = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::PathBackend;

    #[test]
    fn unwritten_bytes_read_as_zeros_and_adopt_moves_them() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let parts = Parts::new(dir.path().join("parts"));
        let mut buf = [9; 8];
        parts.read(3, 0, &mut buf);
        assert_eq!(buf, [0; 8]);
        parts.write(3, 4, b"abcd").unwrap();
        let mut buf = [9; 12];
        parts.read(3, 0, &mut buf);
        assert_eq!(&buf, b"\0\0\0\0abcd\0\0\0\0");
        let backend = PathBackend::new(dir.path().join("out"));
        let rel = RelPath::from_parts(&["Pack", "c.bin"]);
        parts.adopt(3, &backend, &rel).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("out/Pack/c.bin")).unwrap(),
            b"\0\0\0\0abcd"
        );
        assert!(!dir.path().join("parts/3").exists());
        parts.write(4, 0, b"x").unwrap();
        parts.clear();
        assert!(!dir.path().join("parts").exists());
    }
}
