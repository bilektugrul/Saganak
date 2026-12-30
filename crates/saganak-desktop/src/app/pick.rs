//! The system's windows for picking files, kept over the window they were asked from while the rest goes on.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use rfd::AsyncFileDialog;

use super::Presenter;

/// The window the open one was asked from.
#[derive(Clone, Copy)]
struct Over {
    address: usize,
    #[cfg(windows)]
    hwnd: Option<isize>,
}

thread_local! {
    static OVER: Cell<Option<Over>> = const { Cell::new(None) };
}

fn address(window: &slint::Window) -> usize {
    std::ptr::from_ref(window).addr()
}

/// Whether a file is being picked for this window.
pub fn is_over(window: &slint::Window) -> bool {
    OVER.get().is_some_and(|o| o.address == address(window))
}

#[derive(Clone, Copy)]
pub enum Ask {
    File,
    Files,
    Folder,
    Save,
}

/// Asks for one path and gives it to `done`; nothing happens when the person cancels. One that is still open
/// comes to the front instead.
pub fn pick(
    over: &slint::Window,
    dialog: AsyncFileDialog,
    ask: Ask,
    done: impl FnOnce(&Rc<Presenter>, PathBuf) + 'static,
) {
    pick_all(over, dialog, ask, |p, mut paths| {
        if let Some(path) = paths.pop() {
            done(p, path);
        }
    });
}

pub fn pick_all(
    over: &slint::Window,
    dialog: AsyncFileDialog,
    ask: Ask,
    done: impl FnOnce(&Rc<Presenter>, Vec<PathBuf>) + 'static,
) {
    if OVER.get().is_some() {
        #[cfg(windows)]
        if let Some(hwnd) = OVER.get().and_then(|o| o.hwnd) {
            crate::os::raise(hwnd);
        }
        return;
    }
    OVER.set(Some(Over {
        address: address(over),
        #[cfg(windows)]
        hwnd: crate::os::hwnd(over),
    }));
    let dialog = dialog.set_parent(&over.window_handle());
    let spawned = slint::spawn_local(async move {
        let picked = match ask {
            Ask::File => dialog.pick_file().await.map(|f| vec![f]),
            Ask::Files => dialog.pick_files().await,
            Ask::Folder => dialog.pick_folder().await.map(|f| vec![f]),
            Ask::Save => dialog.save_file().await.map(|f| vec![f]),
        };
        OVER.set(None);
        let paths: Vec<PathBuf> = picked.iter().flatten().map(|f| f.path().to_owned()).collect();
        super::with_presenter(|p| {
            if !paths.is_empty() {
                done(p, paths);
            }
            p.picker_closed();
        });
    });
    if spawned.is_err() {
        OVER.set(None);
    }
}
