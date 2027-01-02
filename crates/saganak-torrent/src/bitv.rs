//! librqbit forgets a torrent's fast resume data when it leaves the session; these keep it so the torrent can
//! come back later without checking every piece again.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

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

/// Starts the session empty while keeping every torrent's resume data.
///
/// # Errors
/// The folder can't be written.
pub fn reset_session(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("session.json"), br#"{"torrents":{}}"#)
}

#[derive(Debug)]
pub struct Kept {
    from: PathBuf,
    to: PathBuf,
}

/// Puts the resume data aside before the torrent leaves the session: the pieces it has `now`, if known, as librqbit
/// writes its own file only once in a while.
///
/// # Errors
/// Copying failed.
pub fn keep(dir: &Path, key: &HashKey, now: Option<&[u8]>) -> io::Result<Option<Kept>> {
    let to = bitv(dir, key);
    if !to.exists() {
        return Ok(None);
    }
    let from = to.with_extension("bitv.keep");
    match now {
        Some(have) => std::fs::write(&from, have)?,
        None => {
            std::fs::copy(&to, &from)?;
        }
    }
    Ok(Some(Kept { from, to }))
}

/// Puts the kept copy back once librqbit has deleted its own. A copy that can't be put back stays and is
/// recovered at the next start.
///
/// # Errors
/// The copy couldn't be put back within 2 seconds.
pub async fn put_back(kept: Kept) -> io::Result<()> {
    let mut last = None;
    for _ in 0..20 {
        if !kept.to.exists() {
            match std::fs::rename(&kept.from, &kept.to) {
                Ok(()) => return Ok(()),
                Err(e) => last = Some(e),
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(last.unwrap_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists)))
}

/// At engine start: kept copies whose resume data is gone are put back; others are stale and removed.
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

    #[tokio::test]
    async fn resume_data_survives_leaving_the_session() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let key = [7; 20];
        std::fs::write(bitv(dir.path(), &key), b"bits").unwrap();
        reset_session(dir.path()).unwrap();
        assert!(bitv(dir.path(), &key).exists());
        let kept = keep(dir.path(), &key, None).unwrap().unwrap();
        std::fs::remove_file(bitv(dir.path(), &key)).unwrap();
        put_back(kept).await.unwrap();
        assert_eq!(std::fs::read(bitv(dir.path(), &key)).unwrap(), b"bits");

        let kept = keep(dir.path(), &key, Some(b"more")).unwrap().unwrap();
        std::fs::remove_file(bitv(dir.path(), &key)).unwrap();
        put_back(kept).await.unwrap();
        assert_eq!(std::fs::read(bitv(dir.path(), &key)).unwrap(), b"more");

        let other = [8; 20];
        std::fs::write(dir.path().join(format!("{}.bitv.keep", hex(&other))), b"x").unwrap();
        std::fs::write(dir.path().join(format!("{}.bitv.keep", hex(&key))), b"stale").unwrap();
        assert_eq!(recover_kept(dir.path()).unwrap(), 1);
        assert!(bitv(dir.path(), &other).exists());
        assert_eq!(std::fs::read(bitv(dir.path(), &key)).unwrap(), b"more");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }
}
