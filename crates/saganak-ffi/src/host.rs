//! What Android does for the service: notifications, keeping the process alive, alarms, and folders the person
//! picked through the Storage Access Framework.

use std::ffi::OsString;
use std::io::{self, Read};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use saganak_domain::download::{Download, DownloadId, StorageKind, StorageTarget};
use saganak_domain::files;
use saganak_domain::output::Container;
use saganak_domain::requests::IncomingRequest;
use saganak_domain::settings::ConflictPolicy;
use saganak_engine::{FileSink, Sink};
use saganak_helpers::Runner;
use saganak_service::{
    DeviceKind, HelperKind, Notifier, PathStorage, Platform, Prepared, Router, ScriptRunner, Storage, TorrentProblem,
};

use crate::records::FfiDownload;
use crate::requests::FfiRequest;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum HostError {
    #[error("{reason}")]
    Failed { reason: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for HostError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed { reason: e.reason }
    }
}

fn io_error(e: HostError) -> io::Error {
    io::Error::other(e.to_string())
}

/// Implemented in Kotlin.
#[uniffi::export(with_foreign)]
pub trait Host: Send + Sync {
    fn completed(&self, download: FfiDownload);
    fn failed(&self, download: FfiDownload);
    fn review_needed(&self, download: FfiDownload, missing: i32);
    fn torrent_added(&self, download: FfiDownload);
    fn seeding_done(&self, download: FfiDownload);
    fn torrent_error(&self, download: FfiDownload, problem: FfiTorrentProblem);
    fn cancel_notification(&self, id: i64);
    fn resume_needed(&self, timeout: bool);
    /// A request from another device waits for the person's answer, one of `waiting`.
    fn request_waiting(&self, request: FfiRequest, waiting: u32);
    /// Starts the foreground service; `false` when the system refused.
    fn keep_alive(&self) -> bool;
    fn schedule(&self, id: i64, at: i64);
    fn cancel_schedule(&self, id: i64);
    /// A finished file in a shared folder, for the gallery and other apps.
    fn scan(&self, path: String);
    /// The same for several files at once.
    fn scan_all(&self, paths: Vec<String>);
    /// This device's IPv4 address on the local network, the Wi-Fi one first.
    fn local_address(&self) -> Option<String>;
    /// The router's IPv4 address on the network in use.
    fn default_gateway(&self) -> Option<String>;
    /// Whether the device at this IPv4 address is on the hotspot of this phone; false when that isn't certain.
    fn on_hotspot(&self, address: String) -> bool;
    /// Holds or releases the lock that lets multicast through on Wi-Fi.
    fn multicast(&self, on: bool);

    /// The names in a picked folder (and its sub-folder), for picking a free name.
    fn saf_names(&self, tree: String, sub_dir: Option<String>) -> Result<Vec<String>, HostError>;
    /// Creates a file and returns its address.
    fn saf_create(&self, tree: String, sub_dir: Option<String>, name: String) -> Result<String, HostError>;
    /// A file descriptor the caller owns from now on.
    fn saf_open(&self, uri: String, write: bool) -> Result<i32, HostError>;
    fn saf_exists(&self, uri: String) -> bool;
    /// Renames the file and returns its new address.
    fn saf_rename(&self, uri: String, name: String) -> Result<String, HostError>;
    fn saf_delete(&self, uri: String) -> Result<(), HostError>;
    /// Creates a file at a path under the folder, making its sub-folders; returns its address and the name it got.
    fn saf_create_path(&self, tree: String, path: String) -> Result<FfiCreated, HostError>;
    /// Every file under the folder (or one of its sub-folders), with its path relative to the folder.
    fn saf_list_tree(&self, tree: String, sub_dir: Option<String>) -> Result<Vec<FfiTreeEntry>, HostError>;
    fn saf_delete_dir_if_empty(&self, tree: String, path: String) -> Result<(), HostError>;
    /// Fails when the folder already has something with that name.
    fn saf_rename_dir(&self, tree: String, path: String, name: String) -> Result<(), HostError>;
    /// Whether files in the folder can be written at any position, as torrents need.
    fn saf_probe_seekable(&self, tree: String) -> bool;
    fn saf_free_space(&self, tree: String) -> Option<u64>;

    /// Unpacks Python if needed; only called once the person agreed to install yt-dlp.
    fn prepare_python(&self) -> Result<FfiPython, HostError>;
    fn remove_python(&self);
}

/// Python and `QuickJS` unpacked and ready to run.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiPython {
    pub launcher: String,
    pub stdlib: String,
    pub modules: String,
    pub script: String,
    pub quickjs: String,
    pub library_dir: String,
    pub certificates: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiCreated {
    pub uri: String,
    pub name: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiTreeEntry {
    pub path: String,
    pub uri: String,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfiTorrentProblem {
    NoSpace,
    DiskGone,
    MissingFiles,
    NotMoved,
}

impl From<TorrentProblem> for FfiTorrentProblem {
    fn from(problem: TorrentProblem) -> Self {
        match problem {
            TorrentProblem::NoSpace => Self::NoSpace,
            TorrentProblem::DiskGone => Self::DiskGone,
            TorrentProblem::MissingFiles => Self::MissingFiles,
            TorrentProblem::NotMoved => Self::NotMoved,
        }
    }
}

pub(crate) struct AndroidNotifier(pub Arc<dyn Host>);

impl Notifier for AndroidNotifier {
    fn completed(&self, download: &Download) {
        self.0.completed(download.into());
    }

    fn failed(&self, download: &Download) {
        self.0.failed(download.into());
    }

    fn review_needed(&self, download: &Download, missing: usize) {
        self.0
            .review_needed(download.into(), i32::try_from(missing).unwrap_or(i32::MAX));
    }

    fn cancel(&self, id: DownloadId) {
        self.0.cancel_notification(id.0);
    }

    fn torrent_added(&self, download: &Download) {
        self.0.torrent_added(download.into());
    }

    fn seeding_done(&self, download: &Download) {
        self.0.seeding_done(download.into());
    }

    fn torrent_error(&self, download: &Download, problem: TorrentProblem) {
        self.0.torrent_error(download.into(), problem.into());
    }

    fn resume_needed(&self, timeout: bool) {
        self.0.resume_needed(timeout);
    }

    fn request_waiting(&self, request: &IncomingRequest, waiting: usize) {
        self.0
            .request_waiting(request.into(), u32::try_from(waiting).unwrap_or(u32::MAX));
    }
}

pub(crate) struct AndroidPlatform {
    pub host: Arc<dyn Host>,
    pub ffmpeg: Option<PathBuf>,
    pub cache: PathBuf,
    pub helpers: PathBuf,
    /// The default download folder, the one used instead when it is hidden, and the vault.
    pub download_dir: String,
    pub hidden_download_dir: String,
    pub vault_dir: String,
    /// Whether this build comes with Python and `QuickJS`.
    pub has_python: bool,
    /// The key and the paired devices.
    pub devices: PathBuf,
    pub device_name: String,
    pub visible: Arc<crate::Visible>,
}

impl Platform for AndroidPlatform {
    fn ffmpeg(&self) -> Option<PathBuf> {
        self.ffmpeg.clone()
    }

    fn cache_dir(&self) -> PathBuf {
        self.cache.clone()
    }

    fn helpers_dir(&self) -> Option<PathBuf> {
        Some(self.helpers.clone())
    }

    fn devices_file(&self) -> Option<PathBuf> {
        Some(self.devices.clone())
    }

    fn device_name(&self) -> String {
        self.device_name.clone()
    }

    fn local_address(&self) -> Option<Ipv4Addr> {
        self.host.local_address()?.parse().ok()
    }

    fn on_hotspot(&self, address: Ipv4Addr) -> bool {
        self.host.on_hotspot(address.to_string())
    }

    fn router(&self) -> Router {
        let gateway = self.host.default_gateway().and_then(|g| g.parse().ok());
        gateway.map_or_else(Router::default, Router::at)
    }

    fn device_kind(&self) -> DeviceKind {
        DeviceKind::Phone
    }

    fn containers(&self) -> &'static [Container] {
        &[
            Container::Mp4,
            Container::Mkv,
            Container::Mp3,
            Container::M4a,
            Container::Opus,
            Container::Flac,
        ]
    }

    fn default_folder(&self, kind: StorageKind, hide_default: bool) -> Option<String> {
        match kind {
            StorageKind::Saf => None,
            StorageKind::Vault => Some(self.vault_dir.clone()),
            StorageKind::Default | StorageKind::Path if hide_default => Some(self.hidden_download_dir.clone()),
            StorageKind::Default | StorageKind::Path => Some(self.download_dir.clone()),
        }
    }

    fn helper_kind(&self) -> HelperKind {
        if self.has_python {
            HelperKind::Script
        } else {
            HelperKind::Unsupported
        }
    }

    fn script_runner(&self) -> Result<ScriptRunner, String> {
        let p = self.host.prepare_python().map_err(|e| e.to_string())?;
        let (home, temp) = (self.cache.join("ytdlp-home"), self.cache.join("ytdlp"));
        for dir in [&home, &temp] {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let env: [(&str, OsString); 5] = [
            ("LD_LIBRARY_PATH", p.library_dir.into()),
            ("SSL_CERT_FILE", p.certificates.into()),
            ("HOME", home.clone().into()),
            ("XDG_CACHE_HOME", home.into()),
            ("TMPDIR", temp.into()),
        ];
        Ok(ScriptRunner {
            python: Runner {
                exe: p.launcher.into(),
                args: vec![p.stdlib.into(), p.modules.into(), p.script.into()],
                env: env.into_iter().map(|(k, v)| (k.into(), v)).collect(),
            },
            quickjs: p.quickjs.into(),
        })
    }

    fn remove_script_runner(&self) {
        self.host.remove_python();
    }

    fn page_readers(&self) -> usize {
        2
    }

    fn name(&self) -> &'static str {
        "Android"
    }

    fn keep_alive(&self) -> bool {
        self.host.keep_alive()
    }

    fn in_background(&self) -> bool {
        !self.visible.shown()
    }

    fn multicast(&self, on: bool) {
        self.host.multicast(on);
    }

    fn schedule(&self, id: DownloadId, at: i64) {
        self.host.schedule(id.0, at);
    }

    fn cancel_schedule(&self, id: DownloadId) {
        self.host.cancel_schedule(id.0);
    }
}

/// Plain folders through the file system; picked document folders through Android.
pub(crate) struct AndroidStorage {
    pub host: Arc<dyn Host>,
    pub files: PathStorage,
    /// Folders whose files the gallery should not list.
    pub hidden: Vec<PathBuf>,
    pub naming: Mutex<()>,
}

/// Android records the folder of every kind of target; plain folders are all file paths.
fn as_path(target: &StorageTarget) -> StorageTarget {
    match target.kind {
        StorageKind::Saf | StorageKind::Path => target.clone(),
        StorageKind::Default | StorageKind::Vault => StorageTarget {
            kind: if target.dir_ref.is_some() {
                StorageKind::Path
            } else {
                target.kind
            },
            ..target.clone()
        },
    }
}

#[allow(unsafe_code)]
pub(crate) fn file_of(fd: i32) -> std::fs::File {
    #[cfg(unix)]
    {
        use std::os::fd::FromRawFd;
        // SAFETY: Android detached the descriptor for us; nothing else owns or closes it.
        unsafe { std::fs::File::from_raw_fd(fd) }
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        unreachable!("document folders exist only on Android")
    }
}

impl AndroidStorage {
    fn for_gallery(&self, path: &Path) -> bool {
        !self.hidden.iter().any(|h| path.starts_with(h))
            && !path
                .components()
                .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
    }

    fn saf_tree(target: &StorageTarget) -> io::Result<String> {
        target
            .dir_ref
            .clone()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no folder chosen"))
    }

    fn free_name(&self, target: &StorageTarget, desired: &str, also_part: bool) -> io::Result<String> {
        let names = self
            .host
            .saf_names(Self::saf_tree(target)?, target.sub_dir.clone())
            .map_err(io_error)?;
        Ok(files::unique_name(desired, |name| {
            names.iter().any(|n| n == name) || (also_part && names.iter().any(|n| *n == format!("{name}.part")))
        }))
    }
}

impl Storage for AndroidStorage {
    fn local_dir(&self, target: &StorageTarget) -> Option<PathBuf> {
        if target.kind == StorageKind::Saf {
            None
        } else {
            self.files.local_dir(&as_path(target))
        }
    }

    fn free_space(&self, target: &StorageTarget) -> Option<u64> {
        if target.kind == StorageKind::Saf {
            self.host.saf_free_space(Self::saf_tree(target).ok()?)
        } else {
            self.files.free_space(&as_path(target))
        }
    }

    #[cfg(feature = "torrent")]
    fn torrent_backend(&self, target: &StorageTarget) -> io::Result<Arc<dyn saganak_torrent::storage::FileBackend>> {
        if target.kind != StorageKind::Saf {
            return self.files.torrent_backend(&as_path(target));
        }
        let tree = Self::saf_tree(target)?;
        if !self.host.saf_probe_seekable(tree.clone()) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "this folder can't hold torrent files",
            ));
        }
        Ok(Arc::new(crate::saf_backend::SafBackend::new(
            Arc::clone(&self.host),
            tree,
        )))
    }

    fn prepare(&self, target: &StorageTarget, desired: &str, policy: ConflictPolicy) -> io::Result<Prepared> {
        if target.kind != StorageKind::Saf {
            return self.files.prepare(&as_path(target), desired, policy);
        }
        let _naming = self.naming.lock().unwrap_or_else(PoisonError::into_inner);
        let name = match policy {
            ConflictPolicy::Rename => self.free_name(target, desired, true)?,
            ConflictPolicy::Overwrite => desired.to_owned(),
        };
        let part = self.free_name(target, &format!("{name}.part"), false)?;
        let uri = self
            .host
            .saf_create(Self::saf_tree(target)?, target.sub_dir.clone(), part)
            .map_err(io_error)?;
        Ok(Prepared { name, file_ref: uri })
    }

    fn exists(&self, target: &StorageTarget, file_ref: &str) -> bool {
        if target.kind == StorageKind::Saf {
            self.host.saf_exists(file_ref.to_owned())
        } else {
            self.files.exists(target, file_ref)
        }
    }

    fn open_sink(&self, target: &StorageTarget, part: &str, preallocate: Option<u64>) -> io::Result<Arc<dyn Sink>> {
        if target.kind != StorageKind::Saf {
            return self.files.open_sink(&as_path(target), part, preallocate);
        }
        let file = file_of(self.host.saf_open(part.to_owned(), true).map_err(io_error)?);
        if let Some(size) = preallocate
            && file.metadata()?.len() < size
        {
            file.set_len(size)?;
        }
        Ok(Arc::new(FileSink::from_file(file)))
    }

    fn open_input(&self, target: &StorageTarget, file_ref: &str) -> io::Result<Box<dyn Read + Send>> {
        if target.kind != StorageKind::Saf {
            return self.files.open_input(target, file_ref);
        }
        Ok(Box::new(file_of(
            self.host.saf_open(file_ref.to_owned(), false).map_err(io_error)?,
        )))
    }

    fn open_shared(&self, place: &str) -> io::Result<std::fs::File> {
        if place.starts_with("content://") {
            Ok(file_of(self.host.saf_open(place.to_owned(), false).map_err(io_error)?))
        } else {
            self.files.open_shared(place)
        }
    }

    fn finish(&self, target: &StorageTarget, part: &str, name: &str, policy: ConflictPolicy) -> io::Result<Prepared> {
        if target.kind != StorageKind::Saf {
            let done = self.files.finish(&as_path(target), part, name, policy)?;
            if self.for_gallery(Path::new(&done.file_ref)) {
                self.host.scan(done.file_ref.clone());
            }
            return Ok(done);
        }
        let _naming = self.naming.lock().unwrap_or_else(PoisonError::into_inner);
        let name = match policy {
            ConflictPolicy::Rename => self.free_name(target, name, false)?,
            ConflictPolicy::Overwrite => name.to_owned(),
        };
        let uri = self.host.saf_rename(part.to_owned(), name.clone()).map_err(io_error)?;
        Ok(Prepared { name, file_ref: uri })
    }

    fn remove_empty_sub_dir(&self, target: &StorageTarget) {
        let Some(sub) = target.sub_dir.clone().filter(|s| !s.is_empty()) else {
            return;
        };
        if target.kind != StorageKind::Saf {
            self.files.remove_empty_sub_dir(&as_path(target));
        } else if let Ok(tree) = Self::saf_tree(target) {
            let _ = self.host.saf_delete_dir_if_empty(tree, sub);
        }
    }

    fn files_finished(&self, files: &[PathBuf]) {
        let shown: Vec<String> = files
            .iter()
            .filter(|f| self.for_gallery(f))
            .map(|f| f.to_string_lossy().into_owned())
            .collect();
        if !shown.is_empty() {
            self.host.scan_all(shown);
        }
    }

    fn delete(&self, target: &StorageTarget, file_ref: &str) -> io::Result<()> {
        if target.kind == StorageKind::Saf {
            self.host.saf_delete(file_ref.to_owned()).map_err(io_error)
        } else {
            self.files.delete(target, file_ref)
        }
    }

    fn local_path(&self, file_ref: &str) -> Option<PathBuf> {
        let path = PathBuf::from(file_ref);
        path.is_absolute().then_some(path)
    }
}
