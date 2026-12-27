//! Open files shared by every torrent, least recently used closed first.

use std::fs::File;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::status::HashKey;

/// The torrent, the file's index and whether the handle can write.
pub type HandleKey = (HashKey, usize, bool);

pub struct HandleBudget {
    capacity: AtomicUsize,
    open: Mutex<Vec<(HandleKey, Arc<File>)>>,
}

impl HandleBudget {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: AtomicUsize::new(capacity.max(2)),
            open: Mutex::new(Vec::new()),
        }
    }

    /// Fits the platform's open-file limits.
    pub fn for_this_system() -> Self {
        Self::new(Self::fitting())
    }

    const fn fitting() -> usize {
        if cfg!(target_os = "android") {
            64
        } else if cfg!(target_os = "macos") {
            128
        } else {
            256
        }
    }

    /// 0 for as many as fit the platform. Files over a smaller limit are closed.
    pub fn set_capacity(&self, wanted: usize) {
        let capacity = if wanted == 0 {
            Self::fitting()
        } else {
            wanted.clamp(16, 4096)
        };
        self.capacity.store(capacity, Ordering::Relaxed);
        let mut list = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let over = list.len().saturating_sub(capacity);
        list.drain(..over);
    }

    /// The open handle, or a new one from `open`.
    pub fn get(&self, key: HandleKey, open: impl FnOnce() -> std::io::Result<File>) -> std::io::Result<Arc<File>> {
        let mut list = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = list.iter().position(|(k, _)| *k == key) {
            let entry = list.remove(i);
            let file = Arc::clone(&entry.1);
            list.push(entry);
            return Ok(file);
        }
        let file = Arc::new(open()?);
        let over = (list.len() + 1).saturating_sub(self.capacity.load(Ordering::Relaxed));
        list.drain(..over);
        list.push((key, Arc::clone(&file)));
        Ok(file)
    }

    /// Closes both handles of one file.
    pub fn close_file(&self, torrent: &HashKey, file: usize) {
        self.open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|((t, f, _), _)| t != torrent || *f != file);
    }

    /// Closes every handle of a torrent.
    pub fn close(&self, torrent: &HashKey) {
        self.open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|((t, _, _), _)| t != torrent);
    }

    pub fn len(&self) -> usize {
        self.open.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn least_recently_used_goes_first() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, b"x").unwrap();
        let budget = HandleBudget::new(2);
        let open = || File::open(&path);
        let key = |i| ([1; 20], i, false);
        budget.get(key(0), open).unwrap();
        budget.get(key(1), open).unwrap();
        budget.get(key(0), open).unwrap();
        budget.get(key(2), open).unwrap();
        let mut opened = false;
        budget
            .get(key(0), || {
                opened = true;
                open()
            })
            .unwrap();
        assert!(!opened, "file 0 was used last, so file 1 was closed");
        budget.set_capacity(40);
        for i in 0..60 {
            budget.get(key(i), open).unwrap();
        }
        assert_eq!(budget.len(), 40);
        budget.set_capacity(1);
        assert_eq!(budget.len(), 16, "fewer would make every read open a file");
        assert_eq!(budget.len(), 2);
        budget.close(&[1; 20]);
        assert!(budget.is_empty());
    }
}
