//! Lets the system forget the pages of a finished file, so a large torrent doesn't push other programs' files out of
//! memory.

use std::fs::File;
use std::io;

pub const WORKS: bool = cfg!(any(target_os = "linux", target_os = "android"));

/// Smaller files aren't worth waiting for the disk.
const WORTH: u64 = 64 * 1024 * 1024;

/// Only pages already on the disk can go, so what is left of the file is written first.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn release(file: &File) -> io::Result<()> {
    if file.metadata()?.len() < WORTH {
        return Ok(());
    }
    file.sync_data()?;
    rustix::fs::fadvise(file, 0, None, rustix::fs::Advice::DontNeed)?;
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[allow(clippy::unnecessary_wraps)]
pub fn release(file: &File) -> io::Result<()> {
    let _ = (file, WORTH);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_released_file_keeps_its_content() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("f");
        let file = File::create_new(&path).unwrap();
        file.set_len(WORTH + 5).unwrap();
        release(&file).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), WORTH + 5);
        release(&File::open(&path).unwrap()).unwrap();
    }
}
