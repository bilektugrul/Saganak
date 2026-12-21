//! Introduces the native messaging host to the browsers in `saganak_ipc::browsers`: a manifest in each browser's
//! folder for them. The helper is copied into the data folder, since the files inside an app image move on every start.

use std::io;
use std::path::{Path, PathBuf};

use saganak_ipc::browsers::{BROWSERS, Browser, Family};

const HOST: &str = "saganak-nmhost";

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from)
}

/// The folders each browser looks in for the host: Mozilla's one for the Firefox family, then each Chromium
/// browser's own. A browser not always written to is skipped when its folder isn't there.
fn folders() -> (Vec<PathBuf>, Vec<PathBuf>) {
    #[cfg(target_os = "macos")]
    let (firefox, root, place) = {
        let support = home().join("Library/Application Support");
        (support.join("Mozilla/NativeMessagingHosts"), support, |b: &Browser| {
            b.mac_support
        })
    };
    #[cfg(not(target_os = "macos"))]
    let (firefox, root, place) = {
        let config = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from);
        (home().join(".mozilla/native-messaging-hosts"), config, |b: &Browser| {
            b.linux_config
        })
    };
    let chromium = BROWSERS
        .iter()
        .filter(|b| b.family == Family::Chromium)
        .filter_map(|b| place(b).map(|p| (b, root.join(p))))
        .filter(|(b, dir)| b.always || dir.is_dir())
        .map(|(_, dir)| dir.join("NativeMessagingHosts"))
        .collect();
    (vec![firefox], chromium)
}

fn manifest(host: &Path, chromium: bool) -> String {
    let mut m = serde_json::json!({
        "name": saganak_ipc::HOST_NAME,
        "description": "Sağanak download manager",
        "path": host,
        "type": "stdio",
    });
    if chromium {
        m["allowed_origins"] =
            serde_json::json!([format!("chrome-extension://{}/", saganak_ipc::CHROMIUM_EXTENSION_ID)]);
    } else {
        m["allowed_extensions"] = serde_json::json!([saganak_ipc::EXTENSION_ID]);
    }
    m.to_string()
}

/// The helper shipped beside the app.
fn shipped_host() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.with_file_name(HOST);
    exe.is_file().then_some(exe)
}

fn manifests(host: &Path) -> Vec<(PathBuf, String)> {
    let (firefox, chromium) = folders();
    let file = format!("{}.json", saganak_ipc::HOST_NAME);
    firefox
        .into_iter()
        .map(|d| (d.join(&file), manifest(host, false)))
        .chain(chromium.into_iter().map(|d| (d.join(&file), manifest(host, true))))
        .collect()
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Whether the browsers will start this app's helper.
pub fn registered(data: &Path) -> bool {
    let Some(shipped) = shipped_host() else { return false };
    let host = data.join(HOST);
    same_file(&shipped, &host)
        && std::fs::read_to_string(host.with_file_name(saganak_ipc::HOST_TARGET_FILE)).is_ok_and(|t| t == target(data))
        && manifests(&host)
            .iter()
            .all(|(file, text)| std::fs::read_to_string(file).is_ok_and(|t| &t == text))
}

fn target(data: &Path) -> String {
    format!("data={}\napp={}\n", data.display(), super::app_path().display())
}

/// Copies the helper into the data folder and writes the browsers' manifests.
pub fn register(data: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let shipped = shipped_host().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, HOST))?;
    let host = data.join(HOST);
    let fresh = host.with_extension("new");
    std::fs::copy(&shipped, &fresh)?;
    std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&fresh, &host)?;
    std::fs::write(host.with_file_name(saganak_ipc::HOST_TARGET_FILE), target(data))?;
    for (file, text) in manifests(&host) {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(file, text)?;
    }
    Ok(())
}
