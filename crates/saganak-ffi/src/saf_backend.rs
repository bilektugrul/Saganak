//! Torrent files in a folder picked through the Storage Access Framework.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use saganak_domain::torrent::RelPath;
use saganak_torrent::storage::{FileBackend, OpenMode};

use crate::host::{Host, file_of};

/// One document address per file, read once from the folder and kept as files are made.
pub struct SafBackend {
    host: Arc<dyn Host>,
    tree: String,
    uris: Mutex<Option<HashMap<String, String>>>,
}

fn host_error(e: crate::host::HostError) -> io::Error {
    io::Error::other(e.to_string())
}

impl SafBackend {
    pub fn new(host: Arc<dyn Host>, tree: String) -> Self {
        Self {
            host,
            tree,
            uris: Mutex::new(None),
        }
    }

    fn with_uris<T>(&self, look: impl FnOnce(&HashMap<String, String>) -> T) -> T {
        let mut uris = self.uris.lock().unwrap_or_else(PoisonError::into_inner);
        look(uris.get_or_insert_with(|| {
            let listed = self.host.saf_list_tree(self.tree.clone(), None).unwrap_or_default();
            listed.into_iter().map(|e| (e.path, e.uri)).collect()
        }))
    }

    fn uri(&self, rel: &RelPath) -> Option<String> {
        self.with_uris(|all| all.get(rel.as_str()).cloned())
    }

    fn remember(&self, rel: &str, uri: Option<String>) {
        let mut uris = self.uris.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(map) = uris.as_mut() {
            match uri {
                Some(uri) => map.insert(rel.to_owned(), uri),
                None => map.remove(rel),
            };
        }
    }

    fn create(&self, rel: &RelPath) -> io::Result<String> {
        let made = self
            .host
            .saf_create_path(self.tree.clone(), rel.as_str().to_owned())
            .map_err(host_error)?;
        if made.name != rel.file_name() {
            let _ = self.host.saf_delete(made.uri);
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("the name {} is not supported here", rel.file_name()),
            ));
        }
        self.remember(rel.as_str(), Some(made.uri.clone()));
        Ok(made.uri)
    }
}

impl FileBackend for SafBackend {
    fn open(&self, rel: &RelPath, mode: OpenMode) -> io::Result<File> {
        let uri = match (self.uri(rel), mode) {
            (Some(uri), _) => uri,
            (None, OpenMode::Create) => self.create(rel)?,
            (None, _) => return Err(io::Error::new(io::ErrorKind::NotFound, rel.as_str().to_owned())),
        };
        let fd = self.host.saf_open(uri, mode != OpenMode::Read).map_err(host_error)?;
        Ok(file_of(fd))
    }

    fn exists(&self, rel: &RelPath) -> bool {
        self.uri(rel).is_some()
    }

    fn list(&self) -> Option<Vec<RelPath>> {
        Some(self.with_uris(|all| all.keys().map(|path| RelPath::from_parts(&[path])).collect()))
    }

    fn len_and_modified(&self, rel: &RelPath) -> io::Result<(u64, i64)> {
        let file = self.open(rel, OpenMode::Read)?;
        let meta = file.metadata()?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        Ok((meta.len(), modified))
    }

    fn created(&self, _rel: &RelPath) -> Option<i64> {
        None
    }

    fn rename(&self, from: &RelPath, to: &RelPath) -> io::Result<()> {
        if from.parent() != to.parent() {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "moving between folders"));
        }
        if self.exists(to) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, to.as_str().to_owned()));
        }
        let uri = self
            .uri(from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, from.as_str().to_owned()))?;
        let renamed = self
            .host
            .saf_rename(uri, to.file_name().to_owned())
            .map_err(host_error)?;
        self.remember(from.as_str(), None);
        self.remember(to.as_str(), Some(renamed));
        Ok(())
    }

    fn rename_dir(&self, path: &str, name: &str) -> io::Result<()> {
        self.host
            .saf_rename_dir(self.tree.clone(), path.to_owned(), name.to_owned())
            .map_err(host_error)?;
        *self.uris.lock().unwrap_or_else(PoisonError::into_inner) = None;
        Ok(())
    }

    fn remove(&self, rel: &RelPath) -> io::Result<()> {
        if let Some(uri) = self.uri(rel) {
            self.host.saf_delete(uri).map_err(host_error)?;
            self.remember(rel.as_str(), None);
        }
        Ok(())
    }

    fn remove_dir_if_empty(&self, rel: &str) -> io::Result<()> {
        self.host
            .saf_delete_dir_if_empty(self.tree.clone(), rel.to_owned())
            .map_err(host_error)
    }

    fn free_space(&self) -> Option<u64> {
        self.host.saf_free_space(self.tree.clone())
    }

    fn local_root(&self) -> Option<PathBuf> {
        None
    }
}
