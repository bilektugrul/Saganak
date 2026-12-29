//! The notification-area icon, its menu, and balloon notifications.

use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos, GetSystemMetrics, HMENU,
    IMAGE_ICON, LoadImageW, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SM_CXICON, SM_CXSMICON, SetForegroundWindow, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP,
    WM_COMMAND, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_USER, WNDCLASSW, WS_OVERLAPPED,
};

use super::{fixed, wide};
use crate::tray_menu::Item;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// A click on the icon.
    Show,
    /// A click on a notification.
    Notification,
    /// A menu entry, by its id.
    Command(u16),
}

const WM_TRAY: u32 = WM_APP + 1;
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
const ICON_ID: u32 = 1;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static SMALL_ICON: AtomicIsize = AtomicIsize::new(0);
static LARGE_ICON: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

struct Menu {
    tooltip: String,
    build: Box<dyn Fn() -> Vec<Item>>,
    handler: Box<dyn Fn(TrayEvent)>,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

fn load_icon(size_metric: i32) -> isize {
    unsafe {
        let size = GetSystemMetrics(size_metric);
        LoadImageW(
            GetModuleHandleW(null_mut()),
            ICON_ID as usize as *const u16,
            IMAGE_ICON,
            size,
            size,
            0,
        ) as isize
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = u32::try_from(std::mem::size_of::<NOTIFYICONDATAW>()).unwrap_or(0);
    nid.hWnd = hwnd;
    nid.uID = ICON_ID;
    nid
}

fn add_icon(hwnd: HWND) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = SMALL_ICON.load(Ordering::Relaxed) as _;
    nid.szTip = MENU.with_borrow(|m| fixed(m.as_ref().map_or("Sağanak", |m| m.tooltip.as_str())));
    unsafe { Shell_NotifyIconW(NIM_ADD, &raw const nid) };
}

fn emit(event: TrayEvent) {
    MENU.with_borrow(|m| {
        if let Some(m) = m {
            (m.handler)(event);
        }
    });
}

/// Fills a Win32 menu; destroying the top menu destroys the submenus too.
fn append(menu: HMENU, items: &[Item]) {
    for item in items {
        unsafe {
            match item {
                Item::Action { id, text, checked } => {
                    let flags = if *checked { MF_STRING | MF_CHECKED } else { MF_STRING };
                    AppendMenuW(menu, flags, usize::from(*id), wide(text).as_ptr());
                }
                Item::Sub { text, items } => {
                    let sub = CreatePopupMenu();
                    append(sub, items);
                    AppendMenuW(menu, MF_STRING | MF_POPUP, sub as usize, wide(text).as_ptr());
                }
                Item::Separator => {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
                }
            }
        }
    }
}

fn show_menu(hwnd: HWND) {
    let Some(items) = MENU.with_borrow(|m| m.as_ref().map(|m| (m.build)())) else {
        return;
    };
    unsafe {
        let menu = CreatePopupMenu();
        append(menu, &items);
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&raw mut at);
        // The menu closes when clicking elsewhere only if its owner is in front.
        SetForegroundWindow(hwnd);
        TrackPopupMenu(menu, TPM_RIGHTBUTTON, at.x, at.y, 0, hwnd, null_mut());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
            match (lparam as u32) & 0xFFFF {
                WM_LBUTTONUP => emit(TrayEvent::Show),
                NIN_BALLOONUSERCLICK => emit(TrayEvent::Notification),
                WM_RBUTTONUP => show_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_COMMAND => {
            if let Ok(id) = u16::try_from(wparam & 0xFFFF) {
                emit(TrayEvent::Command(id));
            }
            0
        }
        // Explorer restarted; the icon has to be added again.
        _ if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            add_icon(hwnd);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Adds the icon; menu clicks and clicks on notifications reach `handler` on this (the interface) thread.
pub fn install(tooltip: &str, build: impl Fn() -> Vec<Item> + 'static, handler: impl Fn(TrayEvent) + 'static) -> bool {
    MENU.with_borrow_mut(|m| {
        *m = Some(Menu {
            tooltip: tooltip.to_owned(),
            build: Box::new(build),
            handler: Box::new(handler),
        });
    });
    SMALL_ICON.store(load_icon(SM_CXSMICON), Ordering::Relaxed);
    LARGE_ICON.store(load_icon(SM_CXICON), Ordering::Relaxed);
    let class = wide("SaganakTray");
    let hwnd = unsafe {
        let instance = GetModuleHandleW(null_mut());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(window_proc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&raw const wc);
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            Ordering::Relaxed,
        );
        CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        )
    };
    if hwnd.is_null() {
        return false;
    }
    WINDOW.store(hwnd as isize, Ordering::Relaxed);
    add_icon(hwnd);
    true
}

/// The text shown when the mouse rests on the icon; only a change reaches the system.
pub fn set_tooltip(text: &str) {
    let changed = MENU.with_borrow_mut(|m| match m {
        Some(m) if m.tooltip != text => {
            text.clone_into(&mut m.tooltip);
            true
        }
        _ => false,
    });
    let hwnd = WINDOW.load(Ordering::Relaxed);
    if !changed || hwnd == 0 {
        return;
    }
    let mut nid = data(hwnd as HWND);
    nid.uFlags = NIF_TIP;
    nid.szTip = fixed(text);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const nid) };
}

/// Shows a notification from the tray icon; can be called from any thread.
pub fn notify(title: &str, text: &str) {
    let hwnd = WINDOW.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    let mut nid = data(hwnd as HWND);
    nid.uFlags = NIF_INFO;
    nid.szInfoTitle = fixed(title);
    nid.szInfo = fixed(text);
    nid.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
    nid.hBalloonIcon = LARGE_ICON.load(Ordering::Relaxed) as _;
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const nid) };
}

/// Whether the app keeps running in the tray after its window is closed.
pub fn installed() -> bool {
    WINDOW.load(Ordering::Relaxed) != 0
}

/// Windows always has a tray.
pub fn look_for_host(_tries: u32, _missing: impl FnOnce() + Send + 'static) {}

pub fn remove() {
    let hwnd = WINDOW.swap(0, Ordering::Relaxed);
    if hwnd != 0 {
        let nid = data(hwnd as HWND);
        unsafe { Shell_NotifyIconW(NIM_DELETE, &raw const nid) };
    }
}
