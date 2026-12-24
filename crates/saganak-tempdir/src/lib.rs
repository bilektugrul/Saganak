//! Temporary folders for tests.
//!
//! A run keeps its folders in one folder of its own, next to a file it holds locked. The system lets go of the lock
//! however the run ends, so the next run can tell which folders nobody uses anymore and removes them.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once, PoisonError};
use std::time::Duration;

struct Run {
    folder: PathBuf,
    lock: File,
    live: usize,
}

static RUN: Mutex<Option<Run>> = Mutex::new(None);
static SWEPT: Once = Once::new();
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A folder that is removed with everything in it when this is dropped.
#[derive(Debug)]
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if !remove(&self.0) {
            let _ = LATE.try_with(|late| late.borrow_mut().0.push(std::mem::take(&mut self.0)));
        }
    }
}

/// Folders Windows couldn't remove yet because the test's runtime still had files open in them; it is gone by the
/// time the test's thread ends.
struct Late(Vec<PathBuf>);

thread_local! {
    static LATE: RefCell<Late> = const { RefCell::new(Late(Vec::new())) };
}

impl Drop for Late {
    fn drop(&mut self) {
        for _ in 0..10 {
            self.0.retain(|folder| !remove(folder));
            if self.0.is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Marks a script just written as runnable, through a copy this process never had open for writing: another thread
/// starting a program meanwhile would keep the original "busy".
///
/// # Errors
/// When the copy can't be made.
#[cfg(unix)]
pub fn make_runnable(script: &Path) -> io::Result<()> {
    let made = std::process::Command::new("sh")
        .args([
            "-c",
            r#"cp "$1" "$1.new" && chmod 755 "$1.new" && mv -f "$1.new" "$1""#,
            "sh",
        ])
        .arg(script)
        .status()?;
    if made.success() {
        Ok(())
    } else {
        Err(io::Error::other("the script couldn't be copied"))
    }
}

/// A new empty folder.
///
/// # Errors
/// When the system's temporary folder can't be written to.
pub fn tempdir() -> io::Result<TempDir> {
    let base = base();
    fs::create_dir_all(&base)?;
    SWEPT.call_once(|| sweep(&base));
    let mut run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    let run = match &mut *run {
        Some(run) => run,
        none => none.insert(claim(&base)?),
    };
    let folder = run.folder.join(next().to_string());
    fs::create_dir(&folder)?;
    run.live += 1;
    Ok(TempDir(folder))
}

fn base() -> PathBuf {
    std::env::temp_dir().join("saganak-tests")
}

fn next() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn claim(base: &Path) -> io::Result<Run> {
    for _ in 0..100 {
        let folder = base.join(format!("{}-{}", std::process::id(), next()));
        let name = folder.with_extension("lock");
        let lock = match File::options().write(true).create_new(true).open(&name) {
            Ok(lock) => lock,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        // Another run may have swept the file away before it was locked.
        if lock.try_lock().is_ok() && name.exists() {
            fs::create_dir(&folder)?;
            return Ok(Run { folder, lock, live: 0 });
        }
    }
    Err(io::Error::other("no free name for the test folder"))
}

/// Whether `folder` is gone; the run's own folder goes with its last one.
fn remove(folder: &Path) -> bool {
    if !gone(folder) {
        return false;
    }
    let mut run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(r) = &mut *run {
        r.live -= 1;
        if r.live == 0
            && let Some(r) = run.take()
            && gone(&r.folder)
        {
            let _ = fs::remove_file(r.folder.with_extension("lock"));
            drop(r.lock);
        }
    }
    true
}

fn gone(folder: &Path) -> bool {
    match fs::remove_dir_all(folder) {
        Ok(()) => true,
        Err(e) => e.kind() == ErrorKind::NotFound,
    }
}

/// Removes the folders of runs that ended without doing it themselves.
fn sweep(base: &Path) {
    for entry in fs::read_dir(base).into_iter().flatten().flatten() {
        let name = entry.path();
        if name.extension().is_none_or(|e| e != "lock") {
            continue;
        }
        let Ok(lock) = File::options().write(true).open(&name) else {
            continue;
        };
        if lock.try_lock().is_ok() && gone(&name.with_extension("")) {
            let _ = fs::remove_file(&name);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    use super::*;

    const CHILD: &str = "SAGANAK_TEMPDIR_CHILD";

    #[test]
    fn a_folder_goes_with_its_content() {
        let dir = tempdir().unwrap();
        let path = dir.path().to_path_buf();
        fs::create_dir(path.join("sub")).unwrap();
        fs::write(path.join("sub").join("a.bin"), b"x").unwrap();
        drop(dir);
        assert!(!path.exists());
    }

    #[test]
    fn a_folder_with_an_open_file_goes_when_the_thread_ends() {
        let path = std::thread::spawn(|| {
            let dir = tempdir().unwrap();
            let path = dir.path().to_path_buf();
            let mut options = File::options();
            options.write(true).create_new(true);
            #[cfg(windows)]
            std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
            let open = options.open(path.join("a.bin")).unwrap();
            drop(dir);
            #[cfg(windows)]
            assert!(path.exists(), "the open file holds it");
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                drop(open);
            });
            path
        })
        .join()
        .unwrap();
        assert!(!path.exists());
    }

    /// Not a test of its own: the run the next one kills.
    #[test]
    fn child() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.bin"), b"x").unwrap();
        println!("\nfolder={}", dir.path().display());
        std::thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn a_killed_run_is_swept_and_a_living_one_is_not() {
        let mut run = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::child", "--nocapture"])
            .env(CHILD, "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(run.stdout.take().unwrap());
        let folder = out
            .lines()
            .map_while(Result::ok)
            .find_map(|l| l.strip_prefix("folder=").map(PathBuf::from))
            .unwrap();
        sweep(&base());
        assert!(folder.join("a.bin").exists(), "it still runs");
        run.kill().unwrap();
        run.wait().unwrap();
        sweep(&base());
        let whole = folder.parent().unwrap();
        assert!(!whole.exists());
        assert!(!whole.with_extension("lock").exists());
    }
}
