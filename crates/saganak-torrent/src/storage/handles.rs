//! Open files shared by every torrent, least recently used closed first.

use std::collections::HashMap;
use std::fs::File;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::status::HashKey;

/// The torrent, the file's index and whether the handle can write.
pub type HandleKey = (HashKey, usize, bool);

pub struct HandleBudget {
    capacity: AtomicUsize,
    open: Mutex<Vec<(HandleKey, Arc<File>)>>,
    /// Files being opened, so that nobody opens one twice and nobody else waits for a slow disk.
    opening: Mutex<HashMap<HandleKey, Arc<Mutex<()>>>>,
}

impl HandleBudget {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: AtomicUsize::new(capacity.max(2)),
            open: Mutex::new(Vec::new()),
            opening: Mutex::default(),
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
        if let Some(file) = self.used(&key) {
            return Ok(file);
        }
        let turn = {
            let mut opening = self.opening.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(opening.entry(key).or_default())
        };
        let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(file) = self.used(&key) {
            return Ok(file);
        }
        let opened = open().map(Arc::new);
        if let Ok(file) = &opened {
            let mut list = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            let over = (list.len() + 1).saturating_sub(self.capacity.load(Ordering::Relaxed));
            list.drain(..over);
            list.push((key, Arc::clone(file)));
        }
        self.opening.lock().unwrap_or_else(PoisonError::into_inner).remove(&key);
        opened
    }

    /// The handle, which now counts as the one used last.
    fn used(&self, key: &HandleKey) -> Option<Arc<File>> {
        let mut list = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let i = list.iter().position(|(k, _)| k == key)?;
        let entry = list.remove(i);
        let file = Arc::clone(&entry.1);
        list.push(entry);
        Some(file)
    }

    /// Closes both handles of one file.
    pub fn close_file(&self, torrent: &HashKey, file: usize) {
        self.close_those(|(t, f, _)| t == torrent && *f == file);
    }

    /// Closes every handle of a torrent.
    pub fn close(&self, torrent: &HashKey) {
        self.close_those(|(t, _, _)| t == torrent);
    }

    /// Waits for those being opened, so nothing in `get`'s `open` may close files or need what a caller of this holds.
    fn close_those(&self, which: impl Fn(&HandleKey) -> bool) {
        let turns: Vec<_> = {
            let opening = self.opening.lock().unwrap_or_else(PoisonError::into_inner);
            let those = opening.iter().filter(|(key, _)| which(key));
            those.map(|(_, turn)| Arc::clone(turn)).collect()
        };
        for turn in turns {
            drop(turn.lock().unwrap_or_else(PoisonError::into_inner));
        }
        self.open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(key, _)| !which(key));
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
        budget.close(&[1; 20]);
        assert!(budget.is_empty());
    }

    #[test]
    fn closing_waits_for_a_file_being_opened() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, b"x").unwrap();
        let budget = HandleBudget::new(4);
        let (started, starts) = std::sync::mpsc::channel();
        let (go, goes) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let (budget, path) = (&budget, &path);
            scope.spawn(move || {
                let open = || {
                    started.send(()).unwrap();
                    goes.recv().unwrap();
                    File::open(path)
                };
                budget.get(([1; 20], 0, false), open).unwrap();
            });
            starts.recv().unwrap();
            let closer = scope.spawn(|| budget.close(&[1; 20]));
            std::thread::sleep(std::time::Duration::from_millis(100));
            assert!(!closer.is_finished());
            go.send(()).unwrap();
        });
        assert!(budget.is_empty());
    }
}
