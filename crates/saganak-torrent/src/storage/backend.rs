use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use saganak_domain::torrent::RelPath;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    Read,
    /// An existing file, for reading and writing.
    Write,
    /// Made when missing, for reading and writing.
    Create,
}

/// Files listed in one folder at most.
const MOST_LISTED: usize = 200_000;

pub trait FileBackend: Send + Sync {
    /// # Errors
    /// The file can't be opened in that mode.
    fn open(&self, rel: &RelPath, mode: OpenMode) -> io::Result<File>;
    /// # Errors
    /// The file ends before the buffer is full, or reading failed.
    fn read(&self, file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
        saganak_engine::read_exact_at(file, buf, offset)
    }
    /// # Errors
    /// The disk is full or gone, or writing failed.
    fn write(&self, file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
        saganak_engine::write_all_at(file, buf, offset)
    }
    fn exists(&self, rel: &RelPath) -> bool;
    /// Every file there; `None` where that can't be told.
    fn list(&self) -> Option<Vec<RelPath>> {
        None
    }
    /// # Errors
    /// The file is missing.
    fn len_and_modified(&self, rel: &RelPath) -> io::Result<(u64, i64)>;
    fn created(&self, rel: &RelPath) -> Option<i64>;
    /// # Errors
    /// `to` exists, or the rename failed.
    fn rename(&self, from: &RelPath, to: &RelPath) -> io::Result<()>;
    /// Gives a folder another name, for places where files can't be renamed into another folder.
    ///
    /// # Errors
    /// The name is taken, the folder is missing, or it can't be done here.
    fn rename_dir(&self, path: &str, name: &str) -> io::Result<()> {
        let _ = (path, name);
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
    /// # Errors
    /// The file couldn't be removed.
    fn remove(&self, rel: &RelPath) -> io::Result<()>;
    /// # Errors
    /// The folder couldn't be removed although empty.
    fn remove_dir_if_empty(&self, rel: &str) -> io::Result<()>;
    fn free_space(&self) -> Option<u64>;
    fn local_root(&self) -> Option<PathBuf>;
}

/// Files under a folder on a local disk.
pub struct PathBackend {
    pub root: PathBuf,
    /// How files are deleted: straight away or to the bin.
    pub remover: fn(&Path) -> io::Result<()>,
}

impl PathBackend {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            remover: |p| std::fs::remove_file(p),
        }
    }

    fn path(&self, rel: &RelPath) -> PathBuf {
        rel.parts().fold(self.root.clone(), |p, part| p.join(part))
    }
}

fn millis(t: std::time::SystemTime) -> Option<i64> {
    t.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
}

impl FileBackend for PathBackend {
    fn open(&self, rel: &RelPath, mode: OpenMode) -> io::Result<File> {
        let path = self.path(rel);
        let mut options = OpenOptions::new();
        options.read(true);
        match mode {
            OpenMode::Read => {}
            OpenMode::Write => {
                options.write(true);
            }
            OpenMode::Create => {
                options.write(true).create(true);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
            options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
        }
        options.open(path)
    }

    fn exists(&self, rel: &RelPath) -> bool {
        self.path(rel).is_file()
    }

    fn list(&self) -> Option<Vec<RelPath>> {
        let mut all = Vec::new();
        let mut open = vec![(self.root.clone(), String::new())];
        while let Some((dir, above)) = open.pop() {
            // A folder that can't be read has nothing to offer.
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else {
                    continue;
                };
                let path = format!("{above}{name}");
                if kind.is_dir() {
                    open.push((entry.path(), format!("{path}/")));
                } else if kind.is_file() {
                    all.push(RelPath::from_parts(&[path]));
                }
                if all.len() >= MOST_LISTED {
                    return Some(all);
                }
            }
        }
        Some(all)
    }

    fn len_and_modified(&self, rel: &RelPath) -> io::Result<(u64, i64)> {
        let meta = std::fs::metadata(self.path(rel))?;
        Ok((meta.len(), meta.modified().ok().and_then(millis).unwrap_or(0)))
    }

    fn created(&self, rel: &RelPath) -> Option<i64> {
        std::fs::metadata(self.path(rel)).ok()?.created().ok().and_then(millis)
    }

    fn rename(&self, from: &RelPath, to: &RelPath) -> io::Result<()> {
        let target = self.path(to);
        if target.exists() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(self.path(from), target)
    }

    fn remove(&self, rel: &RelPath) -> io::Result<()> {
        (self.remover)(&self.path(rel))
    }

    fn remove_dir_if_empty(&self, rel: &str) -> io::Result<()> {
        let dir = rel.split('/').fold(self.root.clone(), |p, part| p.join(part));
        match std::fs::remove_dir(&dir) {
            Err(e) if dir.read_dir().is_ok_and(|mut d| d.next().is_some()) => {
                drop(e);
                Ok(())
            }
            other => other,
        }
    }

    fn free_space(&self) -> Option<u64> {
        saganak_engine::available_space(&self.root).ok()
    }

    fn local_root(&self) -> Option<PathBuf> {
        Some(self.root.clone())
    }
}
