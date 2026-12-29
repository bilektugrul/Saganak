//! The tray icon on Linux and macOS, drawn by Slint, and system notifications.

use std::cell::RefCell;
use std::rc::Rc;
#[cfg(not(target_os = "macos"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_os = "macos"))]
use std::time::Duration;

use slint::{ModelRc, VecModel};

use crate::tray_menu::Item;
use crate::{TrayEntry, TrayIcon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    Show,
    #[expect(dead_code, reason = "notify-send and osascript report no clicks")]
    Notification,
    Command(u16),
}

struct Tray {
    icon: TrayIcon,
    build: Box<dyn Fn() -> Vec<Item>>,
    shown: Vec<Item>,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

#[cfg(not(target_os = "macos"))]
static NO_HOST: AtomicBool = AtomicBool::new(false);

fn entries(items: &[Item]) -> ModelRc<TrayEntry> {
    let list: Vec<TrayEntry> = items
        .iter()
        .filter_map(|i| match i {
            Item::Action { id, text, checked } => Some(TrayEntry {
                id: i32::from(*id),
                text: text.as_str().into(),
                checked: *checked,
            }),
            _ => None,
        })
        .collect();
    ModelRc::new(VecModel::from(list))
}

/// Splits the menu at its separators into the component's groups; the two submenus are the limits and the finish
/// actions.
fn paint(icon: &TrayIcon, items: &[Item]) {
    let mut groups: Vec<Vec<Item>> = vec![Vec::new()];
    let mut subs = Vec::new();
    for item in items {
        match item {
            Item::Separator => groups.push(Vec::new()),
            Item::Sub { text, items } => subs.push((text.clone(), items.clone())),
            Item::Action { .. } => {
                if let Some(g) = groups.last_mut() {
                    g.push(item.clone());
                }
            }
        }
    }
    let group = |i: usize| entries(groups.get(i).map_or(&[][..], Vec::as_slice));
    icon.set_open_group(group(0));
    icon.set_run_group(group(1));
    icon.set_view_group(group(2));
    icon.set_quit_group(group(3));
    if let Some((title, items)) = subs.first() {
        icon.set_limit_title(title.as_str().into());
        icon.set_limits(entries(items));
    }
    if let Some((title, items)) = subs.get(1) {
        icon.set_done_title(title.as_str().into());
        icon.set_done(entries(items));
    }
}

pub fn install(tooltip: &str, build: impl Fn() -> Vec<Item> + 'static, handler: impl Fn(TrayEvent) + 'static) -> bool {
    let Ok(icon) = TrayIcon::new() else { return false };
    icon.set_tip(tooltip.into());
    let handler = Rc::new(handler);
    let on_click = Rc::clone(&handler);
    icon.on_icon_clicked(move || on_click(TrayEvent::Show));
    icon.on_command(move |id| {
        if let Ok(id) = u16::try_from(id) {
            handler(TrayEvent::Command(id));
        }
    });
    let shown = build();
    paint(&icon, &shown);
    TRAY.set(Some(Tray {
        icon,
        build: Box::new(build),
        shown,
    }));
    true
}

/// Whether the app keeps running in the tray after its window is closed.
#[cfg(target_os = "macos")]
pub fn installed() -> bool {
    TRAY.with_borrow(Option::is_some)
}

/// Whether the app keeps running in the tray after its window is closed.
#[cfg(not(target_os = "macos"))]
pub fn installed() -> bool {
    TRAY.with_borrow(Option::is_some) && !NO_HOST.load(Ordering::Relaxed)
}

#[cfg(target_os = "macos")]
pub fn look_for_host(_tries: u32, _missing: impl FnOnce() + Send + 'static) {}

/// Asks in the background whether the desktop shows tray icons, as GNOME does only with an extension. After a sign-in
/// the panel may come later than the app, hence the tries.
#[cfg(not(target_os = "macos"))]
pub fn look_for_host(tries: u32, missing: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let found = (0..tries).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_secs(3));
            }
            host_answers()
        });
        NO_HOST.store(!found, Ordering::Relaxed);
        if !found {
            missing();
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn host_answers() -> bool {
    let asked = std::process::Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--reply-timeout=2000",
            "--dest=org.kde.StatusNotifierWatcher",
            "/StatusNotifierWatcher",
            "org.freedesktop.DBus.Properties.Get",
            "string:org.kde.StatusNotifierWatcher",
            "string:IsStatusNotifierHostRegistered",
        ])
        .output();
    let Ok(out) = asked else { return true };
    shows_icons(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(target_os = "macos"))]
fn shows_icons(reply: &str) -> bool {
    reply.contains("boolean true")
}

/// The hover text; the menu is refreshed with it, only when its entries changed.
pub fn set_tooltip(text: &str) {
    TRAY.with_borrow_mut(|t| {
        let Some(t) = t else { return };
        if t.icon.get_tip() != text {
            t.icon.set_tip(text.into());
        }
        let items = (t.build)();
        if items != t.shown {
            paint(&t.icon, &items);
            t.shown = items;
        }
    });
}

/// Shows a system notification; can be called from any thread.
#[cfg(target_os = "macos")]
pub fn notify(title: &str, text: &str) {
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let script = format!("display notification {} with title {}", quote(text), quote(title));
    let _ = std::process::Command::new("osascript").args(["-e", &script]).spawn();
}

/// Shows a system notification; can be called from any thread.
#[cfg(not(target_os = "macos"))]
pub fn notify(title: &str, text: &str) {
    let _ = std::process::Command::new("notify-send")
        .args(["--app-name=Sağanak", "--icon=saganak", title, text])
        .spawn();
}

pub fn remove() {
    TRAY.take();
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::shows_icons;

    #[test]
    fn only_a_registered_panel_shows_icons() {
        assert!(shows_icons("method return time=1.2\n   variant       boolean true\n"));
        assert!(!shows_icons("method return time=1.2\n   variant       boolean false\n"));
        assert!(!shows_icons(""));
    }
}
