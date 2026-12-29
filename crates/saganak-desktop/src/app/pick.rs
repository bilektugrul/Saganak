//! The system's windows for picking files, kept over the window they were asked from while the rest goes on.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use rfd::AsyncFileDialog;

use super::Presenter;

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy)]
pub enum Ask {
    File,
    #[cfg(feature = "torrent")]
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
    if OPEN.replace(true) {
        return;
    }
    let dialog = dialog.set_parent(&over.window_handle());
    let spawned = slint::spawn_local(async move {
        let picked = match ask {
            Ask::File => dialog.pick_file().await.map(|f| vec![f]),
            #[cfg(feature = "torrent")]
            Ask::Files => dialog.pick_files().await,
            Ask::Folder => dialog.pick_folder().await.map(|f| vec![f]),
            Ask::Save => dialog.save_file().await.map(|f| vec![f]),
        };
        OPEN.set(false);
        let paths: Vec<PathBuf> = picked.iter().flatten().map(|f| f.path().to_owned()).collect();
        if !paths.is_empty() {
            super::with_presenter(|p| done(p, paths));
        }
    });
    if spawned.is_err() {
        OPEN.set(false);
    }
}
