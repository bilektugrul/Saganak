//! The system's windows for picking files, kept over the window they were asked from while the rest goes on.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use rfd::AsyncFileDialog;

use super::Presenter;

thread_local! {
    /// The window the open one was asked from, by its address.
    static OVER: Cell<Option<usize>> = const { Cell::new(None) };
}

fn address(window: &slint::Window) -> usize {
    std::ptr::from_ref(window).addr()
}

/// Whether a file is being picked for this window.
pub fn is_over(window: &slint::Window) -> bool {
    OVER.get() == Some(address(window))
}

#[derive(Clone, Copy)]
pub enum Ask {
    File,
    Files,
    Folder,
    Save,
}

/// Asks for one path and gives it to `done`; nothing happens when the person cancels or another one is still open.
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
        return;
    }
    OVER.set(Some(address(over)));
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
