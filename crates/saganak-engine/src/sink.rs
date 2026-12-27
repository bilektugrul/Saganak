use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// Where downloaded bytes go. Several connections write at different positions at the same time.
pub trait Sink: Send + Sync {
    fn write_at(&self, position: u64, data: &[u8]) -> io::Result<()>;

    /// Reads back bytes written before.
    fn read_at(&self, position: u64, buf: &mut [u8]) -> io::Result<()>;

    /// Makes what was written durable; progress is saved only after this.
    fn sync(&self) -> io::Result<()>;

    /// Cuts the file to `size` if it is longer.
    fn truncate(&self, size: u64) -> io::Result<()>;
}

pub struct FileSink {
    file: File,
    /// Windows holds every write back while the handle it goes through is flushed, so flushing has a handle of its
    /// own.
    #[cfg(windows)]
    flush: Option<File>,
}

impl FileSink {
    /// Opens or creates the file and sizes it to `preallocate`. An empty file is made sparse where the file system
    /// allows, so far writes don't fill the gap with zeros; that takes no space on the disk yet.
    pub fn open(path: &Path, preallocate: Option<u64>) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let len = file.metadata()?.len();
        if len == 0 {
            sparse::mark(&file);
        }
        if let Some(size) = preallocate
            && len < size
        {
            file.set_len(size)?;
        }
        Ok(Self {
            file,
            #[cfg(windows)]
            flush: OpenOptions::new().write(true).open(path).ok(),
        })
    }
}

impl FileSink {
    /// Writes into a file opened elsewhere, e.g. a document Android handed over.
    pub fn from_file(file: File) -> Self {
        Self {
            file,
            #[cfg(windows)]
            flush: None,
        }
    }
}

impl Sink for FileSink {
    fn write_at(&self, position: u64, data: &[u8]) -> io::Result<()> {
        positional::write_all_at(&self.file, data, position)
    }

    fn read_at(&self, position: u64, buf: &mut [u8]) -> io::Result<()> {
        positional::read_exact_at(&self.file, buf, position)
    }

    fn sync(&self) -> io::Result<()> {
        #[cfg(windows)]
        let file = self.flush.as_ref().unwrap_or(&self.file);
        #[cfg(not(windows))]
        let file = &self.file;
        file.sync_data()
    }

    fn truncate(&self, size: u64) -> io::Result<()> {
        if self.file.metadata()?.len() > size {
            self.file.set_len(size)?;
        }
        Ok(())
    }
}

#[cfg(unix)]
mod positional {
    use std::fs::File;
    use std::io;
    use std::os::unix::fs::FileExt;

    pub fn write_all_at(file: &File, data: &[u8], position: u64) -> io::Result<()> {
        file.write_all_at(data, position)
    }

    pub fn read_exact_at(file: &File, buf: &mut [u8], position: u64) -> io::Result<()> {
        file.read_exact_at(buf, position)
    }
}

#[cfg(windows)]
mod positional {
    use std::fs::File;
    use std::io;
    use std::os::windows::fs::FileExt;

    pub fn write_all_at(file: &File, mut data: &[u8], mut position: u64) -> io::Result<()> {
        while !data.is_empty() {
            let n = file.seek_write(data, position)?;
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "the disk took no bytes"));
            }
            data = &data[n..];
            position += n as u64;
        }
        Ok(())
    }

    pub fn read_exact_at(file: &File, mut buf: &mut [u8], mut position: u64) -> io::Result<()> {
        while !buf.is_empty() {
            let n = file.seek_read(buf, position)?;
            if n == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }
            buf = &mut buf[n..];
            position += n as u64;
        }
        Ok(())
    }
}

pub use positional::{read_exact_at, write_all_at};
pub use sparse::mark as mark_sparse;

/// Windows fills every byte before a far write with zeros unless the file is sparse; on a large file that takes
/// minutes and can't be stopped. The flag can only be set while the file is still empty.
#[cfg(windows)]
mod sparse {
    use std::fs::File;
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;

    #[allow(unsafe_code)]
    pub fn mark(file: &File) {
        let mut returned = 0u32;
        // SAFETY: the handle is open for writing and lives for the call; FSCTL_SET_SPARSE takes no buffers.
        unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &raw mut returned,
                std::ptr::null_mut(),
            );
        }
    }
}

#[cfg(not(windows))]
mod sparse {
    pub fn mark(_file: &std::fs::File) {}
}

/// Keeps bytes in memory; for tests.
#[derive(Default)]
pub struct MemorySink {
    bytes: Mutex<Vec<u8>>,
}

impl MemorySink {
    pub fn with_bytes(bytes: Vec<u8>) -> Self {
        Self {
            bytes: Mutex::new(bytes),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.bytes.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Sink for MemorySink {
    fn write_at(&self, position: u64, data: &[u8]) -> io::Result<()> {
        let mut bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        let start = usize::try_from(position).map_err(io::Error::other)?;
        let end = start + data.len();
        if bytes.len() < end {
            bytes.resize(end, 0);
        }
        bytes[start..end].copy_from_slice(data);
        Ok(())
    }

    fn read_at(&self, position: u64, buf: &mut [u8]) -> io::Result<()> {
        let bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        let start = usize::try_from(position).map_err(io::Error::other)?;
        let found = bytes
            .get(start..start + buf.len())
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        buf.copy_from_slice(found);
        Ok(())
    }

    fn sync(&self) -> io::Result<()> {
        Ok(())
    }

    fn truncate(&self, size: u64) -> io::Result<()> {
        let mut bytes = self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        bytes.truncate(usize::try_from(size).map_err(io::Error::other)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn writing_near_the_end_of_a_large_file_is_quick() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("big.part");
        let size = 16u64 * 1024 * 1024 * 1024;
        let sink = FileSink::open(&path, Some(size)).unwrap();
        let started = Instant::now();
        sink.write_at(size - 1024 * 1024, &vec![7u8; 64 * 1024]).unwrap();
        sink.sync().unwrap();
        drop(sink);
        let took = started.elapsed();
        assert!(took.as_secs() < 2, "writing at a far position took {took:?}");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), size);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_made_empty_beforehand_becomes_sparse() {
        use std::os::windows::fs::MetadataExt;
        const SPARSE: u32 = 0x200;
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("made.part");
        File::create(&path).unwrap();
        drop(FileSink::open(&path, Some(1 << 20)).unwrap());
        let meta = std::fs::metadata(&path).unwrap();
        assert_ne!(meta.file_attributes() & SPARSE, 0);
        assert_eq!(meta.len(), 1 << 20);
    }

    #[test]
    fn synced_bytes_are_in_the_file_and_it_can_still_be_renamed() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("a.part");
        let sink = FileSink::open(&path, Some(8)).unwrap();
        sink.write_at(3, b"hello").unwrap();
        sink.sync().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"\0\0\0hello");
        let renamed = dir.path().join("a.bin");
        std::fs::rename(&path, &renamed).unwrap();
        sink.write_at(0, b"abc").unwrap();
        sink.sync().unwrap();
        assert_eq!(std::fs::read(&renamed).unwrap(), b"abchello");
    }

    #[test]
    fn positional_writes_and_truncation() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let path = dir.path().join("a.part");
        let sink = FileSink::open(&path, None).unwrap();
        sink.write_at(4, b"world").unwrap();
        sink.write_at(0, b"hey ").unwrap();
        sink.truncate(7).unwrap();
        drop(sink);
        assert_eq!(std::fs::read(&path).unwrap(), b"hey wor");
    }
}
