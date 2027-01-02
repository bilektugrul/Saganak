//! What the service needs from the platform it runs on.

use std::fs;
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use saganak_domain::download::{Download, DownloadId, StorageKind, StorageTarget};
use saganak_domain::files::{self, FileCategory};
use saganak_domain::output::Container;
use saganak_domain::requests::IncomingRequest;
use saganak_domain::settings::ConflictPolicy;
use saganak_engine::{FileSink, Sink};

use crate::devices::DeviceKind;

/// A file the service made: the name it got and the reference to reach it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub name: String,
    pub file_ref: String,
}

/// The folders downloads are written to. References are file paths, or document addresses on Android.
pub trait Storage: Send + Sync {
    /// Picks the final name to use and creates an empty partial file for it.
    fn prepare(&self, target: &StorageTarget, desired: &str, policy: ConflictPolicy) -> io::Result<Prepared>;

    fn exists(&self, target: &StorageTarget, file_ref: &str) -> bool;

    fn open_sink(&self, target: &StorageTarget, part: &str, preallocate: Option<u64>) -> io::Result<Arc<dyn Sink>>;

    fn open_input(&self, target: &StorageTarget, file_ref: &str) -> io::Result<Box<dyn Read + Send>>;

    /// Opens a file of this device to send it; `place` is its path, or a document address on Android.
    fn open_shared(&self, place: &str) -> io::Result<fs::File> {
        // Looked at first, as opening a pipe would wait for its other end.
        if !fs::metadata(place)?.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
        }
        fs::File::open(place)
    }

    /// Puts another app's partial file in the place of `part`, an empty one [`Self::prepare`] just made.
    fn take_part(&self, _target: &StorageTarget, _from: &str, _part: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Moves the partial file to its final name.
    fn finish(&self, target: &StorageTarget, part: &str, name: &str, policy: ConflictPolicy) -> io::Result<Prepared>;

    fn delete(&self, target: &StorageTarget, file_ref: &str) -> io::Result<()>;

    /// The reference as a local file, when it is one; streams keep their working files next to it.
    /// The folder on a local disk the target points at, when it is one.
    fn local_dir(&self, target: &StorageTarget) -> Option<PathBuf> {
        let _ = target;
        None
    }

    /// Free bytes in the target folder, when the system tells.
    fn free_space(&self, target: &StorageTarget) -> Option<u64> {
        let dir = self.local_dir(target)?;
        let existing = dir.ancestors().find(|d| d.exists())?;
        saganak_engine::available_space(existing).ok()
    }

    /// Removes the target's subfolder when nothing is left in it.
    fn remove_empty_sub_dir(&self, target: &StorageTarget) {
        if target.sub_dir.as_ref().is_some_and(|s| !s.is_empty())
            && let Some(dir) = self.local_dir(target)
        {
            let _ = fs::remove_dir(dir);
        }
    }

    /// Where a torrent's files are read and written: a local folder, or a document folder on Android.
    /// # Errors
    /// The target can't hold torrent files.
    #[cfg(feature = "torrent")]
    fn torrent_backend(&self, target: &StorageTarget) -> io::Result<Arc<dyn saganak_torrent::storage::FileBackend>> {
        self.local_dir(target)
            .map(|dir| {
                Arc::new(saganak_torrent::storage::PathBackend::new(dir))
                    as Arc<dyn saganak_torrent::storage::FileBackend>
            })
            .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "torrents need a folder on this device"))
    }

    /// Files that got their final name without [`Storage::finish`], as a torrent's do.
    fn files_finished(&self, _files: &[PathBuf]) {}

    fn local_path(&self, file_ref: &str) -> Option<PathBuf> {
        let path = PathBuf::from(file_ref);
        path.is_absolute().then_some(path)
    }

    /// The folder name a category goes to when downloads are sorted into folders.
    fn category_folder(&self, category: FileCategory) -> &'static str {
        match category {
            FileCategory::Video => "Video",
            FileCategory::Music => "Music",
            FileCategory::Document => "Documents",
            FileCategory::Archive => "Archives",
            FileCategory::App => "Apps",
            FileCategory::Image => "Images",
            FileCategory::Other => "Other",
        }
    }
}

/// Plain folders on disk: the default folder, or the folder a download names.
pub struct PathStorage {
    default_dir: PathBuf,
    /// Removes finished files; partial files are always deleted outright.
    remover: fn(&Path) -> io::Result<()>,
    /// Picking a free name and taking it must not interleave between downloads.
    naming: Mutex<()>,
}

impl PathStorage {
    pub fn new(default_dir: impl Into<PathBuf>) -> Self {
        Self {
            default_dir: default_dir.into(),
            remover: remove_file,
            naming: Mutex::new(()),
        }
    }

    /// Uses `remover` for finished files, e.g. to move them to the Recycle Bin.
    #[must_use]
    pub fn with_remover(mut self, remover: fn(&Path) -> io::Result<()>) -> Self {
        self.remover = remover;
        self
    }

    fn dir(&self, target: &StorageTarget) -> PathBuf {
        let base = match (target.kind, &target.dir_ref) {
            (StorageKind::Path, Some(dir)) => PathBuf::from(dir),
            _ => self.default_dir.clone(),
        };
        target.sub_dir.as_ref().map_or(base.clone(), |sub| base.join(sub))
    }
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn unique_in(dir: &Path, desired: &str, also_part: bool) -> String {
    files::unique_name(desired, |name| {
        dir.join(name).exists() || (also_part && dir.join(format!("{name}.part")).exists())
    })
}

impl Storage for PathStorage {
    fn local_dir(&self, target: &StorageTarget) -> Option<PathBuf> {
        Some(self.dir(target))
    }

    fn prepare(&self, target: &StorageTarget, desired: &str, policy: ConflictPolicy) -> io::Result<Prepared> {
        let dir = self.dir(target);
        fs::create_dir_all(&dir)?;
        let _naming = self.naming.lock().unwrap_or_else(PoisonError::into_inner);
        let name = match policy {
            ConflictPolicy::Rename => unique_in(&dir, desired, true),
            ConflictPolicy::Overwrite => desired.to_owned(),
        };
        let part = dir.join(unique_in(&dir, &format!("{name}.part"), false));
        fs::OpenOptions::new().write(true).create_new(true).open(&part)?;
        Ok(Prepared {
            name,
            file_ref: part.to_string_lossy().into_owned(),
        })
    }

    fn exists(&self, _target: &StorageTarget, file_ref: &str) -> bool {
        Path::new(file_ref).exists()
    }

    fn open_sink(&self, _target: &StorageTarget, part: &str, preallocate: Option<u64>) -> io::Result<Arc<dyn Sink>> {
        if let Some(parent) = Path::new(part).parent() {
            fs::create_dir_all(parent)?;
        }
        Ok(Arc::new(FileSink::open(Path::new(part), preallocate)?))
    }

    fn open_input(&self, _target: &StorageTarget, file_ref: &str) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(fs::File::open(file_ref)?))
    }

    fn take_part(&self, _target: &StorageTarget, from: &str, part: &str) -> io::Result<()> {
        fs::rename(from, part)
    }

    fn finish(&self, target: &StorageTarget, part: &str, name: &str, policy: ConflictPolicy) -> io::Result<Prepared> {
        let dir = Path::new(part)
            .parent()
            .map_or_else(|| self.dir(target), Path::to_path_buf);
        let _naming = self.naming.lock().unwrap_or_else(PoisonError::into_inner);
        let name = match policy {
            ConflictPolicy::Rename => unique_in(&dir, name, false),
            ConflictPolicy::Overwrite => {
                let _ = fs::remove_file(dir.join(name));
                name.to_owned()
            }
        };
        let dest = dir.join(&name);
        if fs::rename(part, &dest).is_err() {
            fs::copy(part, &dest)?;
            fs::remove_file(part)?;
        }
        Ok(Prepared {
            name,
            file_ref: dest.to_string_lossy().into_owned(),
        })
    }

    fn delete(&self, _target: &StorageTarget, file_ref: &str) -> io::Result<()> {
        let path = Path::new(file_ref);
        if path.extension().is_some_and(|e| e == "part") {
            remove_file(path)
        } else {
            (self.remover)(path)
        }
    }
}

/// Tells the person about downloads outside the app's window; every method does nothing by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TorrentProblem {
    NoSpace,
    DiskGone,
    MissingFiles,
    /// Its files couldn't be moved to another folder and are where they were.
    NotMoved,
}

pub trait Notifier: Send + Sync {
    fn completed(&self, _download: &Download) {}
    fn failed(&self, _download: &Download) {}
    fn review_needed(&self, _download: &Download, _missing: usize) {}
    fn cancel(&self, _id: DownloadId) {}
    fn torrent_added(&self, _download: &Download) {}
    /// A torrent reached its share limit.
    fn seeding_done(&self, _download: &Download) {}
    /// A torrent can't go on because of its disk or files.
    fn torrent_error(&self, _download: &Download, _problem: TorrentProblem) {}
    /// Downloads were paused by the system and need the person to resume them.
    fn resume_needed(&self, _timeout: bool) {}
    /// A request from another device waits for the person's answer, one of `waiting`.
    fn request_waiting(&self, _request: &IncomingRequest, _waiting: usize) {}
}

pub struct NoNotifier;

impl Notifier for NoNotifier {}

/// What a downloaded helper can be on this device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HelperKind {
    /// A program of its own.
    #[default]
    Program,
    /// A script the app's own interpreter runs.
    Script,
    /// Neither; this build has no interpreter.
    Unsupported,
}

/// The app's own interpreters for helper scripts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptRunner {
    pub python: saganak_helpers::Runner,
    pub quickjs: PathBuf,
}

/// The network's way out, as far as opening a port on it goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Router {
    /// Where it takes NAT-PMP and PCP requests; `None` when it isn't known.
    pub mapper: Option<SocketAddr>,
    /// The system says the network is a public one.
    pub public: bool,
}

impl Router {
    pub fn at(gateway: Ipv4Addr) -> Self {
        Self {
            mapper: Some((gateway, saganak_net::natpmp::PORT).into()),
            public: false,
        }
    }
}

/// Facts about the device and ways to keep the process alive.
pub trait Platform: Send + Sync {
    /// ffmpeg, for streams whose audio comes separately.
    fn ffmpeg(&self) -> Option<PathBuf>;

    /// Where working files go when downloads aren't plain files.
    fn cache_dir(&self) -> PathBuf;

    /// Where Sağanak keeps state that must survive, such as torrent resume data.
    fn data_dir(&self) -> PathBuf {
        self.cache_dir()
    }

    /// Where this device's key and the devices it is paired with are kept; `None` when it has no such thing.
    fn devices_file(&self) -> Option<PathBuf> {
        None
    }

    /// What other devices call this one, unless the person names it.
    fn device_name(&self) -> String {
        "Sağanak".to_owned()
    }

    fn device_kind(&self) -> DeviceKind {
        DeviceKind::computer()
    }

    /// This device's address on the local network.
    fn local_address(&self) -> Option<Ipv4Addr> {
        saganak_ipc::lan::local_address()
    }

    fn router(&self) -> Router {
        Router::default()
    }

    /// Whether the device at `address` is on the hotspot of this one; false when that isn't certain.
    fn on_hotspot(&self, _address: Ipv4Addr) -> bool {
        false
    }

    /// Keeps torrent traffic on this machine with no DHT or fixed ports, and looks at disks and
    /// sharing more often; for tests.
    fn loopback_torrents(&self) -> bool {
        false
    }

    /// Where Sağanak keeps its own helper programs (yt-dlp, Node.js); under the cache folder when `None`.
    fn helpers_dir(&self) -> Option<PathBuf> {
        None
    }

    fn helper_kind(&self) -> HelperKind {
        HelperKind::Program
    }

    /// Gets the interpreters ready; only called once the user has agreed to install a helper.
    fn script_runner(&self) -> Result<ScriptRunner, String> {
        Err("no interpreter".into())
    }

    /// Removes what [`Self::script_runner`] unpacked.
    fn remove_script_runner(&self) {}

    /// How many video pages may be read at once.
    fn page_readers(&self) -> usize {
        tokio::sync::Semaphore::MAX_PERMITS
    }

    /// Whether one of these programs is open on this device, named in lower case without an extension; false where
    /// that can't be seen.
    fn running(&self, _programs: &[&str]) -> bool {
        false
    }

    /// The platform's name ("Windows", "Android"); picks the default browser identity.
    fn name(&self) -> &str;

    /// The containers a finished file can be put into, when there is ffmpeg.
    fn containers(&self) -> &'static [Container] {
        Container::ALL
    }

    /// The folder for a target that names none, where the storage doesn't pick it itself.
    fn default_folder(&self, _kind: StorageKind, _hide_default: bool) -> Option<String> {
        None
    }

    /// Keeps downloads running while the app is in the background; `false` when the system refused.
    fn keep_alive(&self) -> bool {
        true
    }

    /// The app isn't visible and the system may stop it, as on phones.
    fn in_background(&self) -> bool {
        false
    }

    /// Wakes the service at `at` (epoch ms) for a scheduled download even if the process is gone; in-process timers
    /// cover the rest.
    fn schedule(&self, _id: DownloadId, _at: i64) {}

    fn cancel_schedule(&self, _id: DownloadId) {}

    /// Lets multicast traffic through, on systems that drop it to save power.
    fn multicast(&self, _on: bool) {}

    /// Picks the proxy per address: from the operating system's settings, or from the PAC script at `pac`. `None`
    /// when the platform can't.
    fn proxy_lookup(&self, _pac: Option<&str>) -> Option<saganak_net::ProxyLookup> {
        None
    }
}
