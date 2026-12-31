//! The shortcuts the installer made. Older installers gave them an icon of their own, which goes away with the version
//! that made it; the newer ones leave the shortcuts alone in an update so they keep their place.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile,
    STGM_READWRITE,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_UserPinned, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    SLGP_RAWPATH, ShellLink,
};
use windows_core::{GUID, HSTRING, Interface, Result};

const NAME: &str = "Sağanak.lnk";

/// Gives the shortcuts of the installed app the program's own icon.
pub fn mend() {
    if saganak_ipc::place::install_dir().is_none() {
        return;
    }
    each(own_icon);
}

/// Has the shortcuts that start `old` start this copy.
pub fn follow(old: &Path) {
    each(|link, exe| retarget(link, old, exe));
}

fn each(change: impl Fn(&Path, &Path) -> Result<bool>) {
    let Ok(exe) = std::env::current_exe() else { return };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let links = [
        folder(&FOLDERID_Desktop),
        folder(&FOLDERID_Programs),
        folder(&FOLDERID_UserPinned).map(|dir| dir.join("TaskBar")),
    ];
    for link in links.into_iter().flatten().map(|dir| dir.join(NAME)) {
        if link.exists() {
            let _ = change(&link, &exe);
        }
    }
}

fn folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.as_ptr().cast_const().cast()));
        text.map(PathBuf::from)
    }
}

/// Whether the icon had to be changed.
fn own_icon(link: &Path, exe: &Path) -> Result<bool> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = shell.cast()?;
        file.Load(&HSTRING::from(link), STGM_READWRITE)?;
        if !of_installer(&icon(&shell)?) {
            return Ok(false);
        }
        shell.SetIconLocation(&HSTRING::from(exe), 0)?;
        file.Save(&HSTRING::from(link), true)?;
        Ok(true)
    }
}

/// Whether the shortcut started `old`.
fn retarget(link: &Path, old: &Path, exe: &Path) -> Result<bool> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = shell.cast()?;
        file.Load(&HSTRING::from(link), STGM_READWRITE)?;
        let mut path = [0; 1024];
        shell.GetPath(&mut path, std::ptr::null_mut(), SLGP_RAWPATH.0.cast_unsigned())?;
        if text(&path).to_lowercase() != old.to_string_lossy().to_lowercase() {
            return Ok(false);
        }
        shell.SetPath(&HSTRING::from(exe))?;
        if let Some(dir) = exe.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(dir))?;
        }
        if icon(&shell)?.to_lowercase() == old.to_string_lossy().to_lowercase() {
            shell.SetIconLocation(&HSTRING::from(exe), 0)?;
        }
        file.Save(&HSTRING::from(link), true)?;
        Ok(true)
    }
}

fn text(wide: &[u16]) -> String {
    let len = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len])
}

fn icon(shell: &IShellLinkW) -> Result<String> {
    let mut path = [0; 1024];
    let mut index = 0;
    unsafe { shell.GetIconLocation(&mut path, &raw mut index)? };
    Ok(text(&path))
}

fn of_installer(icon: &str) -> bool {
    let icon = icon.to_lowercase();
    icon.contains(r"\microsoft\installer\{") && icon.ends_with(r"\saganak.ico")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const INSTALLED: &str =
        r"C:\Users\Test\AppData\Roaming\Microsoft\Installer\{8F4D1E84-55B8-4837-B1C8-B376BFC361D3}\saganak.ico";

    fn link(path: &Path, exe: &Path, icon: &str) {
        unsafe {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            shell.SetPath(&HSTRING::from(exe)).unwrap();
            shell.SetIconLocation(&HSTRING::from(icon), 0).unwrap();
            let file: IPersistFile = shell.cast().unwrap();
            file.Save(&HSTRING::from(path), true).unwrap();
        }
    }

    fn icon_of(path: &Path) -> String {
        unsafe {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let file: IPersistFile = shell.cast().unwrap();
            file.Load(&HSTRING::from(path), STGM_READWRITE).unwrap();
            icon(&shell).unwrap()
        }
    }

    #[test]
    fn only_the_installers_icon_is_replaced() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let dir = saganak_tempdir::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let (ours, chosen) = (dir.path().join(NAME), dir.path().join("chosen.lnk"));
        link(&ours, &exe, INSTALLED);
        link(&chosen, &exe, r"C:\Icons\mine.ico");

        assert!(own_icon(&ours, &exe).unwrap());
        assert_eq!(icon_of(&ours).to_lowercase(), exe.to_string_lossy().to_lowercase());
        assert!(!own_icon(&ours, &exe).unwrap(), "once is enough");
        assert!(!own_icon(&chosen, &exe).unwrap());
        assert_eq!(icon_of(&chosen), r"C:\Icons\mine.ico");
    }

    #[test]
    fn only_a_shortcut_to_the_old_place_follows() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let dir = saganak_tempdir::tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let (old, path) = (Path::new(r"C:\No such folder\Saganak.exe"), dir.path().join(NAME));
        link(&path, old, &old.to_string_lossy());

        assert!(!retarget(&path, Path::new(r"C:\Another\Saganak.exe"), &exe).unwrap());
        assert!(retarget(&path, old, &exe).unwrap());
        assert_eq!(icon_of(&path).to_lowercase(), exe.to_string_lossy().to_lowercase());
        assert!(!retarget(&path, old, &exe).unwrap(), "it starts the new one now");
    }
}
