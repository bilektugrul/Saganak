//! What is dropped onto a window from other apps: links as text, a browser's link, `.url`, `.txt` and `.torrent` files,
//! and other files for paired devices.

#![allow(
    clippy::ref_as_ptr,
    clippy::inline_always,
    reason = "in the code `#[implement]` writes"
)]

use std::path::{Path, PathBuf};
use std::rc::Rc;

use windows::Win32::Foundation::{HGLOBAL, HWND, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    OleInitialize, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, implement, w};

/// Files larger than this are not read for links.
const MAX_LIST: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hover {
    None,
    Links,
    /// How many files there are to send.
    Files(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dropped {
    Links(String),
    Files(Vec<PathBuf>),
}

pub struct Handlers {
    pub hover: Box<dyn Fn(Hover)>,
    pub dropped: Box<dyn Fn(Dropped)>,
    /// Whether files without links can be sent somewhere.
    pub sends: Box<dyn Fn() -> bool>,
    /// Files aren't looked into for links, and nothing but files is taken.
    pub files_only: bool,
}

/// The address in an Internet Shortcut (`.url`) file.
pub fn url_file_link(content: &str) -> Option<String> {
    content
        .lines()
        .filter_map(|l| l.trim().strip_prefix("URL="))
        .map(str::trim)
        .find(|u| !u.is_empty())
        .map(str::to_owned)
}

fn has_extension(path: &Path, wanted: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| wanted.iter().any(|w| e.eq_ignore_ascii_case(w)))
}

fn is_torrent(path: &Path) -> bool {
    cfg!(feature = "torrent") && has_extension(path, &["torrent"])
}

/// The text the dropped files give: the address of each `.url` file, the contents of each `.txt` file and the path of
/// each `.torrent` file.
pub fn files_text(paths: &[PathBuf]) -> String {
    let mut out = Vec::new();
    for path in paths {
        if is_torrent(path) {
            out.push(path.display().to_string());
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
        if !matches!(ext.as_deref(), Some("url" | "txt")) || too_big(path) {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        match ext.as_deref() {
            Some("url") => out.extend(url_file_link(&text)),
            _ => out.push(text.into_owned()),
        }
    }
    out.join("\n")
}

fn too_big(path: &Path) -> bool {
    std::fs::metadata(path).map_or(true, |m| m.len() > MAX_LIST)
}

/// Whether the files could carry links or are torrents.
fn droppable_files(paths: &[PathBuf]) -> bool {
    paths.iter().any(|p| is_torrent(p) || has_extension(p, &["url", "txt"]))
}

/// What files dragged over the window would do, by their names alone; looking at them could wait for a slow network.
fn hovering(paths: &[PathBuf], sends: bool) -> Hover {
    if droppable_files(paths) {
        Hover::Links
    } else if sends && !paths.is_empty() {
        Hover::Files(paths.len())
    } else {
        Hover::None
    }
}

/// The links in the dropped files, or the files themselves when there are none and they can be sent.
fn taken(paths: Vec<PathBuf>, sends: bool) -> Option<Dropped> {
    let text = files_text(&paths);
    if !offers_nothing(&text) {
        return Some(Dropped::Links(text));
    }
    let files: Vec<PathBuf> = paths.into_iter().filter(|p| sends && p.is_file()).collect();
    (!files.is_empty()).then_some(Dropped::Files(files))
}

fn offers_nothing(text: &str) -> bool {
    crate::adding::waiting::pasted(text).is_empty()
}

#[implement(IDropTarget)]
struct Target {
    handlers: Rc<Handlers>,
    link_format: u16,
}

fn format(cf: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: u32::try_from(TYMED_HGLOBAL.0).unwrap_or(1),
    }
}

/// Copies UTF-16 text out of a global memory block, up to its first NUL.
fn global_text(memory: HGLOBAL) -> Option<String> {
    // SAFETY: the block belongs to the medium, which is released only after this returns; it is locked while
    // read and only as many units as it holds are read.
    unsafe {
        let size = GlobalSize(memory) / 2;
        let ptr = GlobalLock(memory).cast::<u16>();
        if ptr.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(ptr, size);
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        let _ = GlobalUnlock(memory);
        Some(text)
    }
}

fn global_files(memory: HGLOBAL) -> Vec<PathBuf> {
    // SAFETY: as in `global_text`; DragQueryFileW reads the locked DROPFILES block, each name into a buffer of the
    // length it reports.
    unsafe {
        let ptr = GlobalLock(memory);
        if ptr.is_null() {
            return Vec::new();
        }
        let drop = HDROP(ptr);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut paths = Vec::new();
        for i in 0..count {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..got.min(len)])));
        }
        let _ = GlobalUnlock(memory);
        paths
    }
}

fn read(data: &IDataObject, cf: u16) -> Option<Read> {
    let wanted = format(cf);
    // SAFETY: GetData fills a medium we own and release right after reading it.
    unsafe {
        let mut medium = data.GetData(&raw const wanted).ok()?;
        let memory = medium.u.hGlobal;
        let read = if cf == CF_HDROP.0 {
            Read::Files(global_files(memory))
        } else {
            Read::Text(global_text(memory)?)
        };
        ReleaseStgMedium(&raw mut medium);
        Some(read)
    }
}

/// The files of a selection another program hands over.
pub(super) fn files(data: &IDataObject) -> Vec<PathBuf> {
    match read(data, CF_HDROP.0) {
        Some(Read::Files(files)) => files,
        _ => Vec::new(),
    }
}

impl Target {
    /// The links' text, or the files that may hold links or can be sent.
    fn content(&self, data: &IDataObject) -> Option<Read> {
        if self.handlers.files_only {
            return read(data, CF_HDROP.0).filter(|r| matches!(r, Read::Files(f) if !f.is_empty()));
        }
        [self.link_format, CF_UNICODETEXT.0, CF_HDROP.0]
            .into_iter()
            .filter_map(|cf| read(data, cf))
            .find(|r| match r {
                Read::Text(t) => !offers_nothing(t),
                Read::Files(f) => hovering(f, (self.handlers.sends)()) != Hover::None,
            })
    }
}

enum Read {
    Text(String),
    Files(Vec<PathBuf>),
}

fn set_effect(effect: *mut DROPEFFECT, value: DROPEFFECT) {
    if !effect.is_null() {
        // SAFETY: OLE passes a valid pointer for the effect, checked for null above.
        unsafe { *effect = value };
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let hover = match data.as_ref().and_then(|d| self.content(d)) {
            Some(Read::Text(_)) => Hover::Links,
            Some(Read::Files(f)) if self.handlers.files_only => Hover::Files(f.len()),
            Some(Read::Files(f)) => hovering(&f, (self.handlers.sends)()),
            None => Hover::None,
        };
        let none = hover == Hover::None;
        set_effect(effect, if none { DROPEFFECT_NONE } else { DROPEFFECT_COPY });
        (self.handlers.hover)(hover);
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        // SAFETY: OLE passes a valid pointer; the effect chosen on entering is kept.
        let current = if effect.is_null() {
            DROPEFFECT_NONE
        } else {
            unsafe { *effect }
        };
        set_effect(
            effect,
            if current == DROPEFFECT_NONE {
                DROPEFFECT_NONE
            } else {
                DROPEFFECT_COPY
            },
        );
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        (self.handlers.hover)(Hover::None);
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        (self.handlers.hover)(Hover::None);
        let dropped = match data.as_ref().and_then(|d| self.content(d)) {
            Some(Read::Text(t)) => Some(Dropped::Links(t)),
            Some(Read::Files(f)) if self.handlers.files_only => Some(Dropped::Files(f)),
            Some(Read::Files(f)) => taken(f, (self.handlers.sends)()),
            None => None,
        };
        if let Some(dropped) = dropped {
            set_effect(effect, DROPEFFECT_COPY);
            (self.handlers.dropped)(dropped);
        } else {
            set_effect(effect, DROPEFFECT_NONE);
        }
        Ok(())
    }
}

/// Makes the window take dropped links in place of winit's own file drop.
pub fn install(hwnd: isize, handlers: Handlers) {
    let target: IDropTarget = Target {
        handlers: Rc::new(handlers),
        // SAFETY: a static NUL-terminated name.
        link_format: u16::try_from(unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) }).unwrap_or(0),
    }
    .into();
    let hwnd = HWND(hwnd as *mut _);
    // SAFETY: the handle is our own live window; OLE keeps its own reference to the target.
    unsafe {
        let _ = OleInitialize(None);
        let _ = RevokeDragDrop(hwnd);
        let _ = RegisterDragDrop(hwnd, &target);
    }
}

/// What Explorer hands over for these files.
#[cfg(test)]
pub(super) fn selection(paths: &[PathBuf]) -> IDataObject {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{BHID_DataObject, SHCreateShellItemArrayFromIDLists, SHParseDisplayName};
    use windows::core::HSTRING;

    // SAFETY: every list is written by the call before it and freed once, after the last use.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let items: Vec<*const ITEMIDLIST> = paths
            .iter()
            .map(|p| {
                let mut item: *mut ITEMIDLIST = std::ptr::null_mut();
                SHParseDisplayName(&HSTRING::from(p.as_path()), None, &raw mut item, 0, None).unwrap();
                item.cast_const()
            })
            .collect();
        let data = SHCreateShellItemArrayFromIDLists(&items)
            .unwrap()
            .BindToHandler(None, &BHID_DataObject)
            .unwrap();
        for item in items {
            CoTaskMemFree(Some(item.cast()));
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn reads_the_address_of_an_internet_shortcut() {
        let file = "[InternetShortcut]\r\nIDList=\r\nURL=https://example.com/a.zip\r\n";
        assert_eq!(url_file_link(file).as_deref(), Some("https://example.com/a.zip"));
        assert_eq!(url_file_link("[InternetShortcut]\n"), None);
    }

    #[test]
    fn takes_links_from_url_and_text_files_only() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let url = dir.path().join("a.url");
        let txt = dir.path().join("list.txt");
        let bin = dir.path().join("x.bin");
        std::fs::write(&url, "[InternetShortcut]\nURL=https://a.test/1\n").unwrap();
        std::fs::write(&txt, "https://b.test/2\nhttps://b.test/3\n").unwrap();
        std::fs::write(&bin, "https://c.test/4").unwrap();
        let paths = vec![url, txt, bin.clone()];
        assert!(droppable_files(&paths));
        assert!(!droppable_files(&[bin]));
        let links = crate::add::links(&files_text(&paths));
        assert_eq!(links, vec!["https://a.test/1", "https://b.test/2", "https://b.test/3"]);
    }

    #[cfg(feature = "torrent")]
    #[test]
    fn takes_torrent_files_by_their_path() {
        let paths = [r"C:\dl\a.torrent", r"C:\dl\B.TORRENT", r"C:\dl\x.bin"].map(PathBuf::from);
        assert!(droppable_files(&paths[..1]));
        let text = files_text(&paths);
        assert_eq!(text, "C:\\dl\\a.torrent\nC:\\dl\\B.TORRENT");
        assert!(!offers_nothing(&text));
    }

    #[test]
    fn a_window_for_files_takes_a_list_of_links_as_a_file() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let list = dir.path().join("list.txt");
        std::fs::write(&list, "https://a.test/1").unwrap();
        let data = selection(&[list]);
        let dropped = |files_only| {
            let got = Rc::new(RefCell::new(None));
            let log = Rc::clone(&got);
            let handlers = Handlers {
                hover: Box::new(|_| {}),
                dropped: Box::new(move |what| {
                    log.replace(Some(what));
                }),
                sends: Box::new(|| true),
                files_only,
            };
            let target: IDropTarget = Target {
                handlers: Rc::new(handlers),
                link_format: 0,
            }
            .into();
            let mut effect = DROPEFFECT_NONE;
            // SAFETY: the effect is live during the call.
            unsafe { target.Drop(&data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &raw mut effect) }.unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            got.take()
        };
        assert_eq!(dropped(false), Some(Dropped::Links("https://a.test/1".into())));
        let Some(Dropped::Files(files)) = dropped(true) else {
            panic!("no files")
        };
        let names: Vec<_> = files.iter().filter_map(|f| f.file_name()).collect();
        assert_eq!(names, ["list.txt"]);
    }

    #[test]
    fn files_without_links_can_be_sent_when_there_is_a_device() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let film = dir.path().join("film.mkv");
        let folder = dir.path().join("folder");
        let list = dir.path().join("list.txt");
        std::fs::write(&film, "film").unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&list, "https://a.test/1").unwrap();

        let both = vec![film.clone(), folder.clone()];
        assert!(matches!(hovering(&both, true), Hover::Files(2)));
        assert!(matches!(hovering(&both, false), Hover::None));
        assert!(matches!(hovering(&[], true), Hover::None));
        assert!(matches!(hovering(&[film.clone(), list.clone()], true), Hover::Links));

        let Some(Dropped::Files(files)) = taken(both.clone(), true) else {
            panic!("no files")
        };
        assert_eq!(files, std::slice::from_ref(&film), "folders are left out");
        assert!(taken(both, false).is_none());
        assert!(taken(vec![folder], true).is_none());
        let Some(Dropped::Links(links)) = taken(vec![film, list], true) else {
            panic!("no links")
        };
        assert_eq!(links.trim(), "https://a.test/1");
    }
}
