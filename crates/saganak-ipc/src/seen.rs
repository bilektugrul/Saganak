//! Where the extension has talked to the app: the host notes the browser each time a message comes, so the app can
//! tell which browsers have it without asking them. Kept in `extension-seen.json` in the data folder.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::browsers::Family;

const FILE: &str = "extension-seen.json";
const DAY: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// The table's key, or `other:<name>` for a browser it doesn't know.
    pub key: String,
    pub name: String,
    pub family: Family,
    /// The extension's version, when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    /// Seconds since 1970.
    pub at: u64,
}

fn path(data: &Path) -> PathBuf {
    data.join(FILE)
}

/// Every browser the extension was seen in; an unreadable file counts as none.
pub fn read(data: &Path) -> Vec<Seen> {
    std::fs::read(path(data))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// When the record last changed.
pub fn changed_at(data: &Path) -> Option<SystemTime> {
    std::fs::metadata(path(data)).and_then(|m| m.modified()).ok()
}

/// Whether the extension was in use before this record existed: an older helper left a successful answer in its log.
pub fn seen_before_upgrade(data: &Path) -> bool {
    if path(data).exists() {
        return false;
    }
    std::fs::read_to_string(data.join("native-host.log"))
        .is_ok_and(|log| log.lines().any(|l| l.ends_with("result: true")))
}

/// Notes `seen`, replacing the entry for the same browser. Nothing is written when the name and version are the same
/// and it was already noted today.
pub fn record(data: &Path, seen: &Seen) -> std::io::Result<()> {
    static WRITES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let _guard = lock(data);
    let mut all = read(data);
    match all.iter_mut().find(|s| s.key == seen.key) {
        Some(old) if old.name == seen.name && old.extension == seen.extension && old.at / DAY == seen.at / DAY => {
            return Ok(());
        }
        Some(old) => *old = seen.clone(),
        None => all.push(seen.clone()),
    }
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = data.join(format!("extension-seen.{}.{n}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&all).map_err(std::io::Error::other)?)?;
    let mut tries = 0;
    loop {
        match std::fs::rename(&tmp, path(data)) {
            Ok(()) => return Ok(()),
            Err(_) if tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        }
    }
}

/// A lock file held while the record is read and rewritten, so two helpers starting at once don't lose an entry.
struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn lock(data: &Path) -> Option<Lock> {
    let file = data.join("extension-seen.lock");
    for _ in 0..100 {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&file) {
            Ok(_) => return Some(Lock(file)),
            // Windows answers "access denied" while the last holder's lock file is still being deleted.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::PermissionDenied
                ) =>
            {
                // A lock left by a helper that died is ignored after a few seconds.
                let stale = std::fs::metadata(&file)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age.as_secs() > 5);
                if stale {
                    let _ = std::fs::remove_file(&file);
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
            Err(_) => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(key: &str, version: &str, at: u64) -> Seen {
        Seen {
            key: key.into(),
            name: key.into(),
            family: Family::Gecko,
            extension: Some(version.into()),
            at,
        }
    }

    fn dir() -> saganak_tempdir::TempDir {
        saganak_tempdir::tempdir().unwrap()
    }

    #[test]
    fn notes_and_replaces_a_browser() {
        let d = dir();
        record(d.path(), &seen("firefox", "0.3.0", DAY)).unwrap();
        record(d.path(), &seen("chrome", "0.3.0", DAY)).unwrap();
        record(d.path(), &seen("firefox", "0.3.1", DAY * 2)).unwrap();
        let all = read(d.path());
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], seen("firefox", "0.3.1", DAY * 2));
    }

    #[test]
    fn leaves_an_unchanged_entry_alone_the_same_day() {
        let d = dir();
        record(d.path(), &seen("firefox", "0.3.0", DAY)).unwrap();
        record(d.path(), &seen("firefox", "0.3.0", DAY + 60)).unwrap();
        assert_eq!(read(d.path())[0].at, DAY);
        record(d.path(), &seen("firefox", "0.3.0", DAY * 2)).unwrap();
        assert_eq!(read(d.path())[0].at, DAY * 2);
    }

    #[test]
    fn a_broken_file_counts_as_empty() {
        let d = dir();
        std::fs::write(d.path().join(FILE), "{ not json").unwrap();
        assert_eq!(read(d.path()), Vec::new());
        record(d.path(), &seen("edge", "0.3.0", DAY)).unwrap();
        assert_eq!(read(d.path()).len(), 1);
    }

    #[test]
    fn helpers_at_once_lose_nothing() {
        let d = dir();
        let path = d.path().to_path_buf();
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || record(&path, &seen(&format!("b{i}"), "0.3.0", DAY)).unwrap())
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(read(d.path()).len(), 8);
    }

    #[test]
    fn an_older_helpers_log_counts_as_seen() {
        let d = dir();
        assert!(!seen_before_upgrade(d.path()));
        std::fs::write(d.path().join("native-host.log"), "1 result: false\n2 result: true\n").unwrap();
        assert!(seen_before_upgrade(d.path()));
        record(d.path(), &seen("firefox", "0.3.0", DAY)).unwrap();
        assert!(!seen_before_upgrade(d.path()));
    }
}
