//! A file of this device that is being sent, read at any position. It is told by its size and time of change, so two
//! versions of it are never mixed.

use std::fs::{File, Metadata};
use std::io;
use std::time::UNIX_EPOCH;

use saganak_engine::now_ms;

use crate::service::{DownloadService, Inner, lock};

/// What the place of a file that is kept open starts with.
const HELD: &str = "held:";

pub(super) struct Shared {
    file: File,
    size: u64,
    tag: String,
}

/// As an `ETag`, quotes included.
fn tag_of(meta: &Metadata) -> String {
    // Some systems don't tell the time; the size is then all there is to go by.
    let changed = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("\"{:x}-{changed:x}\"", meta.len())
}

impl Shared {
    pub fn of(file: File) -> io::Result<Self> {
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
        }
        Ok(Self {
            size: meta.len(),
            tag: tag_of(&meta),
            file,
        })
    }

    pub const fn size(&self) -> u64 {
        self.size
    }

    pub fn tag(&self) -> &str {
        &self.tag
    }

    pub fn unchanged(&self) -> bool {
        self.file.metadata().is_ok_and(|m| tag_of(&m) == self.tag)
    }

    /// Fills `buf` from the position `from`; an error when the file ends before.
    pub fn read_at(&self, from: u64, buf: &mut [u8]) -> io::Result<()> {
        #[cfg(unix)]
        {
            std::os::unix::fs::FileExt::read_exact_at(&self.file, buf, from)
        }
        #[cfg(windows)]
        {
            let mut done = 0;
            while done < buf.len() {
                let n = std::os::windows::fs::FileExt::seek_read(&self.file, &mut buf[done..], from + done as u64)?;
                if n == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                done += n;
            }
            Ok(())
        }
    }
}

impl Inner {
    /// Opens a file to send by its place: a path, a document address or one that is kept open.
    pub(super) fn open_to_send(&self, place: &str) -> io::Result<Shared> {
        let file = match place.strip_prefix(HELD) {
            Some(number) => {
                let held = lock(&self.devices.held);
                let file = number.parse().ok().and_then(|n: u64| held.get(&n));
                file.ok_or(io::ErrorKind::NotFound)?.try_clone()?
            }
            None => self.storage.open_shared(place)?,
        };
        Shared::of(file)
    }

    /// Whether this is the place of a file that was kept open and isn't any more.
    pub(super) fn was_held(&self, place: &str) -> bool {
        let number = place.strip_prefix(HELD).map(str::parse::<u64>);
        number.is_some_and(|n| n.map_or(true, |n| !lock(&self.devices.held).contains_key(&n)))
    }
}

impl DownloadService {
    /// Keeps a file open to be sent when it can't be opened again by a name; returns its place.
    pub fn hold_file(&self, file: File) -> String {
        let mut held = lock(&self.inner.devices.held);
        let after = held.keys().max().map_or(0, |n| n + 1);
        let number = after.max(now_ms().unsigned_abs());
        held.insert(number, file);
        format!("{HELD}{number}")
    }

    /// Closes the ones of these places that were kept open, unless an offer still needs them.
    pub fn release_files<'a>(&self, places: impl IntoIterator<Item = &'a str>) {
        let mut places = places.into_iter().filter(|p| p.starts_with(HELD)).peekable();
        if places.peek().is_none() {
            return;
        }
        let needed = match self.inner.db.sent().open_places() {
            Ok(needed) => needed,
            Err(e) => {
                self.sent_failed(&e);
                return;
            }
        };
        let mut held = lock(&self.inner.devices.held);
        for place in places.filter(|p| !needed.iter().any(|n| n == p)) {
            if let Some(number) = place.strip_prefix(HELD).and_then(|n| n.parse().ok()) {
                held.remove(&number);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::time::{Duration, SystemTime};

    use super::*;

    #[test]
    fn a_file_is_read_at_any_place() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, (0..100).collect::<Vec<u8>>()).unwrap();
        let shared = Shared::of(File::open(&path).unwrap()).unwrap();
        assert_eq!(shared.size(), 100);
        let mut buf = [0; 4];
        for (from, bytes) in [(96, [96, 97, 98, 99]), (0, [0, 1, 2, 3]), (50, [50, 51, 52, 53])] {
            shared.read_at(from, &mut buf).unwrap();
            assert_eq!(buf, bytes);
        }
        let past = shared.read_at(97, &mut buf).unwrap_err();
        assert_eq!(past.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn a_change_of_the_file_is_noticed() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (path, other) = (dir.path().join("a.bin"), dir.path().join("b.bin"));
        for path in [&path, &other] {
            std::fs::write(path, b"abc").unwrap();
        }
        let shared = Shared::of(File::open(&path).unwrap()).unwrap();
        assert!(shared.unchanged());
        let mut writer = File::options().append(true).open(&path).unwrap();
        writer.write_all(b"d").unwrap();
        writer.sync_all().unwrap();
        assert!(!shared.unchanged(), "it grew");

        let shared = Shared::of(File::open(&other).unwrap()).unwrap();
        let writer = File::options().write(true).open(&other).unwrap();
        writer.set_modified(SystemTime::now() - Duration::from_mins(1)).unwrap();
        assert!(!shared.unchanged(), "it was written with the same size");
        let again = Shared::of(File::open(&other).unwrap()).unwrap();
        assert_ne!(again.tag(), shared.tag());
    }
}
