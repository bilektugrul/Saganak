//! Text values under the user's own part of the registry.

use std::io;
use std::ptr::null;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

use super::wide;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegValue {
    pub key: String,
    /// Empty for the key's default value.
    pub name: &'static str,
    pub data: String,
}

pub fn value(key: &str, name: &'static str, data: &str) -> RegValue {
    RegValue {
        key: key.to_owned(),
        name,
        data: data.to_owned(),
    }
}

pub fn read(key: &str, name: &str) -> Option<String> {
    let mut text = [0_u16; 1024];
    let mut size = u32::try_from(size_of_val(&text)).ok()?;
    // SAFETY: the buffer is live and `size` holds its length in bytes; both strings end with a NUL.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    let len = (size as usize / 2).saturating_sub(1).min(text.len());
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..len]))
}

pub fn write(v: &RegValue) -> io::Result<()> {
    let data = wide(&v.data);
    let bytes = u32::try_from(data.len() * 2).unwrap_or(0);
    // SAFETY: the strings end with a NUL and `bytes` is the length of `data`.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(&v.key).as_ptr(),
            wide(v.name).as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            bytes,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(i32::try_from(status).unwrap_or(0)))
    }
}

pub fn delete_value(key: &str, name: &str) {
    // SAFETY: both strings end with a NUL.
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr()) };
}

pub fn delete_tree(key: &str) {
    // SAFETY: the string ends with a NUL.
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr()) };
}

/// Has Explorer read what files open with again.
pub fn changed() {
    // SAFETY: this event takes no items.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED.cast_signed(), SHCNF_IDLIST, null(), null()) };
}
