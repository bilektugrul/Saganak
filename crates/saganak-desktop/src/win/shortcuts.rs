//! The shortcuts the installer made. Older installers gave them an icon of their own, which goes away with the version
//! that made it; the newer ones leave the shortcuts alone in an update so they keep their place.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile,
    STGM_READWRITE,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_UserPinned, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    ShellLink,
};
use windows_core::{GUID, HSTRING, Interface, Result};

const NAME: &str = "Sağanak.lnk";

/// Gives the shortcuts of the installed app the program's own icon.
pub fn mend() {
    let (Ok(exe), Some(local)) = (std::env::current_exe(), std::env::var_os("LOCALAPPDATA")) else {
        return;
    };
    if exe.parent() != Some(&Path::new(&local).join("Saganak")) {
        return;
    }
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
            let _ = own_icon(&link, &exe);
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

fn icon(shell: &IShellLinkW) -> Result<String> {
    let mut path = [0; 1024];
    let mut index = 0;
    unsafe { shell.GetIconLocation(&mut path, &raw mut index)? };
    let len = path.iter().position(|c| *c == 0).unwrap_or(path.len());
    Ok(String::from_utf16_lossy(&path[..len]))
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
}
