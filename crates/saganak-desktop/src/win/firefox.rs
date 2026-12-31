//! Introduces the native messaging host to the browsers in `saganak_ipc::browsers`: a manifest in the data folder,
//! named in each browser's place in the user's registry. The Firefox family shares Mozilla's place; Vivaldi and Opera
//! read Chrome's.

use std::io;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegGetValueW, RegSetValueExW,
};

use super::wide;

fn key_path() -> String {
    format!(r"Software\Mozilla\NativeMessagingHosts\{}", saganak_ipc::HOST_NAME)
}

fn chromium_key_path(browser: &str) -> String {
    format!(r"{browser}\NativeMessagingHosts\{}", saganak_ipc::HOST_NAME)
}

fn chromium_manifest(host: &Path) -> String {
    serde_json::json!({
        "name": saganak_ipc::HOST_NAME,
        "description": "Sağanak download manager",
        "path": host,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{}/", saganak_ipc::CHROMIUM_EXTENSION_ID)],
    })
    .to_string()
}

/// The helper beside the app.
fn host_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.with_file_name("saganak-nmhost.exe");
    exe.is_file().then_some(exe)
}

fn manifest(host: &Path) -> String {
    serde_json::json!({
        "name": saganak_ipc::HOST_NAME,
        "description": "Sağanak download manager",
        "path": host,
        "type": "stdio",
        "allowed_extensions": [saganak_ipc::EXTENSION_ID],
    })
    .to_string()
}

/// The manifest path the registry names, if any.
fn registered_manifest(path: &str) -> Option<PathBuf> {
    let mut buf = vec![0_u16; 1024];
    let mut size = u32::try_from(buf.len() * 2).unwrap_or(0);
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(path).as_ptr(),
            null_mut(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

/// Whether Firefox will start this app's helper.
pub fn registered(data: &Path) -> bool {
    let Some(host) = host_exe() else { return false };
    let names = |path: &str, file: &Path, text: &str| {
        registered_manifest(path).as_deref() == Some(file) && std::fs::read_to_string(file).is_ok_and(|t| t == text)
    };
    let chromium = data.join("native-host-chromium.json");
    names(&key_path(), &data.join("native-host.json"), &manifest(&host))
        && saganak_ipc::browsers::chromium_registry()
            .all(|b| names(&chromium_key_path(b), &chromium, &chromium_manifest(&host)))
}

/// Writes the manifest and names it in the registry.
pub fn register(data: &Path) -> io::Result<()> {
    let host = host_exe().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "saganak-nmhost.exe"))?;
    let target = host.with_file_name(saganak_ipc::HOST_TARGET_FILE);
    if saganak_ipc::default_data_dir() {
        let _ = std::fs::remove_file(&target);
    } else {
        let app = std::env::current_exe()?;
        std::fs::write(&target, format!("data={}\napp={}\n", data.display(), app.display()))?;
    }
    let file = data.join("native-host.json");
    std::fs::write(&file, manifest(&host))?;
    let chromium = data.join("native-host-chromium.json");
    std::fs::write(&chromium, chromium_manifest(&host))?;
    for browser in saganak_ipc::browsers::chromium_registry() {
        set_default(&chromium_key_path(browser), &chromium)?;
    }
    set_default(&key_path(), &file)
}

/// Takes back what names the helper beside this copy, or a file that is gone.
pub fn forget() {
    let Some(host) = host_exe() else { return };
    let host = serde_json::json!(host).to_string();
    let keys = saganak_ipc::browsers::chromium_registry().map(chromium_key_path);
    for key in keys.chain([key_path()]) {
        let ours = registered_manifest(&key)
            .is_some_and(|file| std::fs::read_to_string(file).map_or(true, |text| text.contains(&host)));
        if ours {
            super::registry::delete_tree(&key);
        }
    }
}

/// Names `file` as the default value of `path` under the user's registry.
fn set_default(path: &str, file: &Path) -> io::Result<()> {
    let mut key: HKEY = null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide(path).as_ptr(),
            0,
            null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            null_mut(),
            &raw mut key,
            null_mut(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(i32::try_from(status).unwrap_or(0)));
    }
    let value = wide(&file.to_string_lossy());
    let bytes = u32::try_from(value.len() * 2).unwrap_or(0);
    let status = unsafe { RegSetValueExW(key, null_mut(), 0, REG_SZ, value.as_ptr().cast(), bytes) };
    unsafe { RegCloseKey(key) };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(i32::try_from(status).unwrap_or(0)))
    }
}
