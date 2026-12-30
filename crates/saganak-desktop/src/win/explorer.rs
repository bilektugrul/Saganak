//! The entry in the right-click menu of files that sends them to a paired device. Explorer hands the whole selection to
//! one process: it starts the program registered for the entry's class, which takes the files as if they were dropped
//! on it.

#![allow(
    clippy::ref_as_ptr,
    clippy::inline_always,
    reason = "in the code `#[implement]` writes"
)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::io;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::rc::Rc;

use saganak_i18n::texts;
use windows::Win32::Foundation::POINTL;
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoInitializeEx, CoRegisterClassObject, CoRevokeClassObject,
    IClassFactory, IClassFactory_Impl, IDataObject, REGCLS_SINGLEUSE,
};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::core::{BOOL, GUID, IUnknown, Interface, Ref, implement};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, KillTimer, MSG, PostThreadMessageW, SetTimer, WM_NULL, WM_TIMER,
};

use super::registry::{RegValue, changed, delete_tree, delete_value, read, value, write};

/// Windows starts the program with this when the entry is picked.
pub const SHARE: &str = "--share-files";

const CLASS: GUID = GUID::from_u128(0x4f13_1e27_ca75_464b_a8cd_d09c_a2e2_6532);
const CLASS_NAME: &str = "{4F131E27-CA75-464B-A8CD-D09CA2E26532}";
const VERB: &str = r"Software\Classes\*\shell\Saganak.Share";
const TEXT: &str = "MUIVerb";
/// Hides the entry; an update of the program leaves it as it is.
const HIDDEN: &str = "LegacyDisable";
/// How long the files are waited for.
const WAIT_MS: u32 = 30_000;

type Taken = Rc<RefCell<Option<Vec<PathBuf>>>>;

// Otherwise Windows calls it on a thread of its own, and the one that waits for the files never wakes up.
#[implement(IDropTarget, Agile = false)]
struct Target {
    taken: Taken,
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        _data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        _effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, _effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let files = data.as_ref().map_or_default(super::drop::files);
        self.taken.replace(Some(files));
        // SAFETY: the pointer is checked for null; the message only wakes this thread, which may have been called while
        // it waited for one.
        unsafe {
            if !effect.is_null() {
                *effect = DROPEFFECT_NONE;
            }
            PostThreadMessageW(GetCurrentThreadId(), WM_NULL, 0, 0);
        }
        Ok(())
    }
}

#[implement(IClassFactory, Agile = false)]
struct Factory {
    taken: Taken,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        _outer: Ref<IUnknown>,
        id: *const GUID,
        object: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        let target: IDropTarget = Target {
            taken: Rc::clone(&self.taken),
        }
        .into();
        // SAFETY: COM passes valid pointers for the wanted interface and where it goes.
        unsafe { target.query(id, object).ok() }
    }

    fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

/// The files the entry was picked for; `None` when Windows doesn't hand them over in time.
pub fn chosen() -> Option<Vec<String>> {
    // SAFETY: the main thread, before anything else on it uses COM or messages.
    let files = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        wait_for_files(WAIT_MS)
    };
    let files = files?.into_iter().map(|f| f.to_string_lossy().into_owned());
    Some(files.collect())
}

/// # Safety
/// The thread is in a COM apartment of its own and nothing else handles its messages.
unsafe fn wait_for_files(wait_ms: u32) -> Option<Vec<PathBuf>> {
    let taken = Taken::default();
    let factory: IClassFactory = Factory {
        taken: Rc::clone(&taken),
    }
    .into();
    // SAFETY: the factory outlives its registration, and the message is a live struct.
    unsafe {
        let class = CoRegisterClassObject(&CLASS, &factory, CLSCTX_LOCAL_SERVER, REGCLS_SINGLEUSE).ok()?;
        let timer = SetTimer(null_mut(), 0, wait_ms, None);
        let mut message = MSG::default();
        while GetMessageW(&raw mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&raw const message);
            let over = message.message == WM_TIMER && message.hwnd.is_null() && message.wParam == timer;
            if over || taken.borrow().is_some() {
                break;
            }
        }
        KillTimer(null_mut(), timer);
        let _ = CoRevokeClassObject(class);
    }
    taken.take()
}

fn command(exe: &Path) -> String {
    format!("\"{}\" {SHARE}", exe.display())
}

fn class_key() -> String {
    format!(r"Software\Classes\CLSID\{CLASS_NAME}")
}

fn server_key() -> String {
    format!(r"{}\LocalServer32", class_key())
}

/// Everything written to show the entry for `exe`.
fn entry_values(exe: &Path, text: &str) -> Vec<RegValue> {
    vec![
        value(&class_key(), "", "Sağanak"),
        value(&server_key(), "", &command(exe)),
        value(VERB, TEXT, text),
        value(VERB, "Icon", &format!("\"{}\",0", exe.display())),
        value(VERB, "MultiSelectModel", "Player"),
        value(VERB, "NeverDefault", ""),
        value(&format!(r"{VERB}\DropTarget"), "Clsid", CLASS_NAME),
    ]
}

/// Whether the entry is there and starts this copy.
fn ours(exe: &Path) -> bool {
    read(&server_key(), "").is_some_and(|c| c.eq_ignore_ascii_case(&command(exe))) && read(VERB, TEXT).is_some()
}

pub fn shown() -> bool {
    std::env::current_exe().is_ok_and(|exe| ours(&exe)) && read(VERB, HIDDEN).is_none()
}

pub fn show(on: bool) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    if on {
        for value in entry_values(&exe, &texts().get("send_with", &[])) {
            write(&value)?;
        }
        delete_value(VERB, HIDDEN);
    } else if ours(&exe) {
        write(&value(VERB, HIDDEN, ""))?;
    }
    changed();
    Ok(())
}

/// Writes the entry in the app's language; the installer knows only English.
pub fn follow_language() {
    let text = texts().get("send_with", &[]);
    let old = |exe: PathBuf| ours(&exe) && read(VERB, TEXT).as_ref() != Some(&text);
    if saganak_ipc::default_data_dir()
        && std::env::current_exe().is_ok_and(old)
        && write(&value(VERB, TEXT, &text)).is_ok()
    {
        changed();
    }
}

/// Takes the entry away before this copy is uninstalled.
pub fn forget() {
    if std::env::current_exe().is_ok_and(|exe| ours(&exe)) {
        delete_tree(VERB);
        delete_tree(&class_key());
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::IAgileObject;
    use windows::Win32::System::Ole::DROPEFFECT_COPY;

    use super::*;

    #[test]
    fn a_whole_selection_comes_in_one_call() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let mut names: Vec<String> = (0..120).map(|i| format!("Tatil {i:03} şğ.txt")).collect();
        for name in &names {
            std::fs::write(dir.path().join(name), "text").unwrap();
        }
        names.push("Klasör".into());
        std::fs::create_dir(dir.path().join("Klasör")).unwrap();
        let paths: Vec<PathBuf> = names.iter().map(|n| dir.path().join(n)).collect();
        let data = super::super::drop::selection(&paths);
        let taken = Taken::default();
        let factory: IClassFactory = Factory {
            taken: Rc::clone(&taken),
        }
        .into();
        let mut effect = DROPEFFECT_COPY;
        // SAFETY: the effect is live during the calls.
        unsafe {
            let target: IDropTarget = factory.CreateInstance(None).unwrap();
            let (keys, at) = (MODIFIERKEYS_FLAGS(0), POINTL::default());
            target.DragEnter(&data, keys, at, &raw mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            target.Drop(&data, keys, at, &raw mut effect).unwrap();
        }
        assert_eq!(effect, DROPEFFECT_NONE, "Explorer must not take the files as moved");
        let files = taken.take().unwrap();
        let mut got: Vec<_> = files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        got.sort();
        names.sort();
        assert_eq!(got, names);
    }

    #[test]
    fn the_files_come_to_the_thread_that_waits() {
        let factory: IClassFactory = Factory {
            taken: Taken::default(),
        }
        .into();
        // SAFETY: the factory is live during the call.
        let target: IDropTarget = unsafe { factory.CreateInstance(None) }.unwrap();
        assert!(factory.cast::<IAgileObject>().is_err());
        assert!(target.cast::<IAgileObject>().is_err());
    }

    #[test]
    fn the_installer_writes_the_same_entry() {
        let installer = include_str!("../../wix/main.wxs");
        let text = saganak_i18n::Texts::new("en").get("send_with", &[]);
        for v in entry_values(Path::new("[INSTALLDIR]Saganak.exe"), &text) {
            let name = if v.name.is_empty() {
                String::new()
            } else {
                format!(" Name=\"{}\"", v.name)
            };
            let data = v.data.replace('"', "&quot;");
            let line = format!("Key=\"{}\"{name} Type=\"string\" Value=\"{data}\"", v.key);
            assert!(installer.contains(&line), "{line}");
        }
    }

    #[test]
    fn the_entry_starts_the_class_it_names() {
        assert_eq!(format!("{{{CLASS:?}}}"), CLASS_NAME);
        assert_eq!(
            command(Path::new(r"C:\Sağanak 1\Saganak.exe")),
            r#""C:\Sağanak 1\Saganak.exe" --share-files"#
        );
    }
}
