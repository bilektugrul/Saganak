//! The maps that tell which pieces of a torrent are here, named by its hash.

use std::io;
use std::path::{Path, PathBuf};

use crate::status::HashKey;

pub fn hex(key: &HashKey) -> String {
    hex_bytes(key)
}

pub fn hex_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(40), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub(crate) fn bitv(dir: &Path, key: &HashKey) -> PathBuf {
    dir.join(format!("{}.bitv", hex(key)))
}

/// Version 0.9.0 copied a map aside while it worked with the torrent. After a crash, copies whose map is gone are put
/// back; others are stale and removed.
///
/// # Errors
/// The folder can't be read.
pub fn recover_kept(dir: &Path) -> io::Result<usize> {
    let mut recovered = 0;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(0);
    };
    for entry in entries {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = name.strip_suffix(".bitv.keep") else {
            continue;
        };
        let target = dir.join(format!("{stem}.bitv"));
        if target.exists() {
            let _ = std::fs::remove_file(&path);
        } else if std::fs::rename(&path, &target).is_ok() {
            recovered += 1;
        }
    }
    Ok(recovered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_left_by_a_crash_are_put_back() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let key = [7; 20];
        std::fs::write(bitv(dir.path(), &key), b"bits").unwrap();
        let other = [8; 20];
        std::fs::write(dir.path().join(format!("{}.bitv.keep", hex(&other))), b"x").unwrap();
        std::fs::write(dir.path().join(format!("{}.bitv.keep", hex(&key))), b"stale").unwrap();
        assert_eq!(recover_kept(dir.path()).unwrap(), 1);
        assert!(bitv(dir.path(), &other).exists());
        assert_eq!(std::fs::read(bitv(dir.path(), &key)).unwrap(), b"bits");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
