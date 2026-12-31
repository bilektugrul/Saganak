//! Getting the browser extension into a browser: the Firefox add-on file opened with the browser, or the Chromium
//! build unpacked into a folder to load from the extensions page.

use std::path::{Path, PathBuf};

use saganak_service::{DownloadService, ExtensionRelease};

#[derive(Debug, PartialEq, Eq)]
pub enum InstallError {
    /// The release has no such file; the release page is the way to get it.
    NotPublished,
    Failed(String),
}

impl From<saganak_net::DownloadError> for InstallError {
    fn from(e: saganak_net::DownloadError) -> Self {
        match e {
            saganak_net::DownloadError::Http { code: 404, .. } => Self::NotPublished,
            other => Self::Failed(saganak_service::mask(&other.to_string())),
        }
    }
}

fn folder(data: &Path) -> PathBuf {
    saganak_ipc::place::extension_dir(data)
}

/// Downloads the Firefox add-on file; a browser installed as a Snap can't read the data folder, so it gets a copy in
/// Downloads.
pub async fn firefox_file(
    service: &DownloadService,
    release: &ExtensionRelease,
    data: &Path,
    program: Option<&Path>,
) -> Result<PathBuf, InstallError> {
    let url = release.xpi_url.as_deref().ok_or(InstallError::NotPublished)?;
    let file = folder(data).join(format!("saganak-{}.xpi", release.version));
    service.fetch_file(url, &file).await?;
    let sandboxed = program.is_some_and(|p| p.starts_with("/snap/") || p.to_string_lossy().contains("flatpak"));
    if sandboxed && let Some(home) = std::env::var_os("HOME") {
        let copy = PathBuf::from(home)
            .join("Downloads")
            .join(file.file_name().unwrap_or_default());
        if std::fs::copy(&file, &copy).is_ok() {
            return Ok(copy);
        }
    }
    Ok(file)
}

/// Opens the add-on file with the browser itself, so it asks to install it; the system's handler when the program
/// isn't known.
pub fn open_with(program: Option<&Path>, file: &Path) {
    let started = program.is_some_and(|p| {
        std::process::Command::new(p)
            .arg(file)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
    });
    if !started {
        crate::platform::open_file(file);
    }
}

/// Downloads and unpacks the Chromium build; returns the folder to load in the extensions page.
pub async fn chromium_folder(
    service: &DownloadService,
    release: &ExtensionRelease,
    data: &Path,
) -> Result<PathBuf, InstallError> {
    let url = release.chromium_url.as_deref().ok_or(InstallError::NotPublished)?;
    let dir = folder(data);
    let zip = dir.join(format!("chromium-{}.zip", release.version));
    service.fetch_file(url, &zip).await?;
    let fail = |e: &dyn std::fmt::Display| InstallError::Failed(e.to_string());
    let bytes = std::fs::read(&zip).map_err(|e| fail(&e))?;
    let fresh = dir.join("chromium.new");
    let _ = std::fs::remove_dir_all(&fresh);
    saganak_net::zip::unpack_to(&bytes, &fresh).map_err(|e| fail(&e))?;
    let _ = std::fs::remove_file(&zip);
    let target = dir.join("chromium");
    replace_folder(&fresh, &target).map_err(|e| fail(&e))?;
    Ok(target)
}

/// Puts `fresh` in the place of `target`, keeping the old folder until the new one is in place. A browser holding a
/// file open can block it for a moment, so each step is tried a few times.
pub fn replace_folder(fresh: &Path, target: &Path) -> std::io::Result<()> {
    fn retry(mut f: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
        let mut last = Ok(());
        for _ in 0..5 {
            last = f();
            if last.is_ok() {
                return last;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        last
    }
    if !fresh.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "unpacked folder"));
    }
    let old = target.with_extension("old");
    let _ = std::fs::remove_dir_all(&old);
    if target.exists() {
        retry(|| std::fs::rename(target, &old))?;
    }
    if let Err(e) = retry(|| std::fs::rename(fresh, target)) {
        let _ = std::fs::rename(&old, target);
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_the_folder_and_keeps_the_old_one_on_failure() {
        let d = saganak_tempdir::tempdir().unwrap();
        let target = d.path().join("chromium");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("v"), "old").unwrap();
        let fresh = d.path().join("chromium.new");
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(fresh.join("v"), "new").unwrap();
        replace_folder(&fresh, &target).unwrap();
        assert_eq!(std::fs::read_to_string(target.join("v")).unwrap(), "new");
        assert!(!fresh.exists() && !d.path().join("chromium.old").exists());
        assert!(replace_folder(&d.path().join("missing"), &target).is_err());
        assert_eq!(std::fs::read_to_string(target.join("v")).unwrap(), "new");
    }

    #[test]
    fn a_missing_file_means_the_release_page() {
        let e: InstallError = saganak_net::DownloadError::Http {
            code: 404,
            message: String::new(),
        }
        .into();
        assert_eq!(e, InstallError::NotPublished);
    }
}
