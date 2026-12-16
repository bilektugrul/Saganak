//! Introduces the native messaging host to Firefox: a manifest in the data folder, named in the user's registry.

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
fn registered_manifest() -> Option<PathBuf> {
    let mut buf = vec![0_u16; 1024];
    let mut size = u32::try_from(buf.len() * 2).unwrap_or(0);
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(&key_path()).as_ptr(),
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
    let (Some(file), Some(host)) = (registered_manifest(), host_exe()) else {
        return false;
    };
    file == data.join("native-host.json") && std::fs::read_to_string(&file).is_ok_and(|text| text == manifest(&host))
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
    let mut key: HKEY = null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide(&key_path()).as_ptr(),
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
