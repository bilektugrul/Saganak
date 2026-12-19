//! The browsers Windows knows: each one's entry under `StartMenuInternet`, for the current user and the computer.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};

use super::wide;

const CLIENTS: &str = r"Software\Clients\StartMenuInternet";

fn value(root: HKEY, path: &str) -> Option<String> {
    let mut buf = vec![0_u16; 2048];
    let mut size = u32::try_from(buf.len() * 2).unwrap_or(0);
    let status = unsafe {
        RegGetValueW(
            root,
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
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut key: HKEY = null_mut();
    if unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &raw mut key) } != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0.. {
        let mut name = [0_u16; 256];
        let mut len = u32::try_from(name.len()).unwrap_or(0);
        let status = unsafe {
            RegEnumKeyExW(
                key,
                i,
                name.as_mut_ptr(),
                &raw mut len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&name[..len as usize]));
    }
    unsafe { RegCloseKey(key) };
    out
}

/// (display name, launch command) of each browser registered for the user, then for the computer.
pub fn entries() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for sub in subkeys(root, CLIENTS) {
            let base = format!(r"{CLIENTS}\{sub}");
            let name = value(root, &base).unwrap_or_else(|| sub.clone());
            let command = value(root, &format!(r"{base}\shell\open\command")).unwrap_or_default();
            out.push((name, command));
        }
    }
    out
}
