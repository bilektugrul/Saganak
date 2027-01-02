use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use crate::{ReadError, file_label};

/// The largest file that is read, apart from download lists.
pub const MOST: u64 = 64 << 20;
/// Entries read from one app at most.
pub const MOST_ENTRIES: usize = 100_000;

pub fn bytes(path: &Path, most: u64) -> Result<Vec<u8>, ReadError> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(ReadError::Damaged(file_label(path)));
    }
    let mut out = Vec::new();
    file.take(most + 1).read_to_end(&mut out)?;
    if out.len() as u64 > most {
        return Err(ReadError::TooLarge(file_label(path)));
    }
    Ok(out)
}

/// A small text file; unreadable bytes become placeholders. `None` when it isn't there.
pub fn text(path: &Path) -> Option<String> {
    let bytes = bytes(path, MOST).ok()?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    Some(String::from_utf8_lossy(bytes).into_owned())
}

pub fn json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&text(path)?).ok()
}
