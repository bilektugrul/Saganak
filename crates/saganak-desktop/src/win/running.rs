//! The programs running now.

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

/// The file name of every running program; none when the system doesn't tell.
pub fn names() -> Vec<String> {
    // SAFETY: a plain call; the handle is closed below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    // SAFETY: the structure holds only numbers and a text field, for which zeroes are valid.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = u32::try_from(size_of::<PROCESSENTRY32W>()).unwrap_or(0);
    let mut out = Vec::new();
    // SAFETY: `entry` is writable and its size is set.
    let mut more = unsafe { Process32FirstW(snap, &raw mut entry) } != 0;
    while more {
        let end = entry.szExeFile.iter().position(|u| *u == 0);
        let name = &entry.szExeFile[..end.unwrap_or(entry.szExeFile.len())];
        out.push(String::from_utf16_lossy(name));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap, &raw mut entry) } != 0;
    }
    // SAFETY: the handle came from the call above and isn't used again.
    unsafe { CloseHandle(snap) };
    out
}
