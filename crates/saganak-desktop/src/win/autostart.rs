//! Starting with Windows: a value under the user's `Run` key opens the app in the tray at sign-in.

use std::io;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};

use super::wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Sağanak";
pub const BACKGROUND_FLAG: &str = "--background";

fn open(access: u32) -> Option<HKEY> {
    let mut key: HKEY = null_mut();
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, access, &raw mut key) };
    (status == ERROR_SUCCESS).then_some(key)
}

fn command(exe: &Path) -> String {
    format!("\"{}\" {BACKGROUND_FLAG}", exe.display())
}

/// Whether it is `exe` that starts.
pub fn starts(exe: &Path) -> bool {
    super::registry::read(RUN_KEY, VALUE).is_some_and(|c| c.eq_ignore_ascii_case(&command(exe)))
}

pub fn enabled() -> bool {
    let Some(key) = open(KEY_QUERY_VALUE) else { return false };
    let status = unsafe {
        RegQueryValueExW(
            key,
            wide(VALUE).as_ptr(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    unsafe { RegCloseKey(key) };
    status == ERROR_SUCCESS
}

pub fn set(on: bool) -> io::Result<()> {
    set_for(&std::env::current_exe()?, on)
}

pub fn set_for(exe: &Path, on: bool) -> io::Result<()> {
    let key = open(KEY_SET_VALUE).ok_or_else(io::Error::last_os_error)?;
    let name = wide(VALUE);
    let status = if on {
        let command = wide(&command(exe));
        let bytes = u32::try_from(command.len() * 2).unwrap_or(0);
        unsafe { RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, command.as_ptr().cast(), bytes) }
    } else {
        unsafe { RegDeleteValueW(key, name.as_ptr()) }
    };
    unsafe { RegCloseKey(key) };
    if status == ERROR_SUCCESS || !on {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(i32::try_from(status).unwrap_or(0)))
    }
}
