use std::io;
use std::path::Path;

use saganak_net::DownloadError;

/// Free bytes on the volume holding `dir`.
pub fn available_space(dir: &Path) -> io::Result<u64> {
    fs4::available_space(dir)
}

/// Fails before the download starts when the disk can't hold `needed` more bytes.
pub fn ensure_space(dir: &Path, needed: u64) -> Result<(), DownloadError> {
    match available_space(dir) {
        Ok(free) if free < needed => Err(DownloadError::Storage(format!(
            "Not enough free space: {needed} bytes needed, {free} free"
        ))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_free_space() {
        let dir = saganak_tempdir::tempdir().unwrap();
        assert!(available_space(dir.path()).unwrap() > 0);
        assert!(ensure_space(dir.path(), 1).is_ok());
        assert!(matches!(
            ensure_space(dir.path(), u64::MAX),
            Err(DownloadError::Storage(_))
        ));
    }
}
