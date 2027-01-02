//! The import page of the settings: the apps on this computer and the last import.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rfd::AsyncFileDialog;
use saganak_i18n::texts;
use saganak_service::import::{Found, Import, LastImport, UndoReport, read_error_text};
use slint::{ComponentHandle, Global, ModelRc, VecModel};

use super::import_window::importing;
use super::pick::{Ask, pick};
use super::{Presenter, later};
use crate::{ImportSource, ImportState, calendar};

struct Source {
    found: Found,
    running: bool,
    read: Option<Result<Arc<Import>, String>>,
}

#[derive(Default)]
struct Page {
    sources: Vec<Source>,
    looking: bool,
    /// Answers of an earlier look are dropped.
    turn: u32,
    stop: Arc<AtomicBool>,
    message: String,
    last: Option<(String, bool)>,
    undone: String,
    undoing: bool,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::default();
}

/// Ends the reading and lets go of what was read.
pub(super) fn forget() {
    PAGE.with_borrow_mut(|p| {
        p.stop.store(true, Ordering::Relaxed);
        p.turn += 1;
        p.sources.clear();
        p.looking = false;
        p.message.clear();
        p.undone.clear();
    });
}

pub(super) fn counts(torrents: usize, downloads: usize) -> String {
    let t = texts();
    let mut parts = Vec::new();
    if torrents > 0 {
        parts.push(t.get("import_count_torrents", &[&torrents]));
    }
    if downloads > 0 {
        parts.push(t.get("import_count_downloads", &[&downloads]));
    }
    parts.join(", ")
}

fn row(source: &Source) -> ImportSource {
    let place = source.found.place.shown();
    let detail = match &source.read {
        None => place,
        Some(Err(why)) => why.clone(),
        Some(Ok(import)) => match counts(import.bundle.torrents.len(), import.bundle.downloads.len()) {
            counts if counts.is_empty() => place,
            counts => format!("{counts} · {place}"),
        },
    };
    ImportSource {
        name: source.found.app.label().into(),
        detail: detail.into(),
        running: source.running,
        ready: matches!(source.read, Some(Ok(_))),
        wrong: matches!(source.read, Some(Err(_))),
    }
}

/// The last import in a line, and whether it was cut short.
fn told(last: &LastImport) -> (String, bool) {
    let app = match last.app.label() {
        "" => texts().get("import_files", &[]),
        app => app.to_owned(),
    };
    let mut parts = vec![app];
    parts.extend(calendar::local(last.at).map(|at| at.strftime("%d.%m.%Y %H:%M").to_string()));
    parts.push(counts(last.report.torrents, last.report.downloads));
    if last.report.settings > 0 {
        parts.push(texts().get("import_count_settings", &[&last.report.settings]));
    }
    parts.retain(|p| !p.is_empty());
    (parts.join(" · "), !last.finished)
}

fn undone(report: &UndoReport) -> String {
    let mut text = texts().get("import_undone", &[&report.removed]);
    if !report.kept.is_empty() {
        text.push_str(" · ");
        text.push_str(&texts().get("import_undone_kept", &[&report.kept.len()]));
    }
    text
}

impl Presenter {
    /// Looks for other apps, and reads each to tell what it holds.
    pub(super) fn import_look(&self) {
        let (turn, stop) = PAGE.with_borrow_mut(|p| {
            p.stop.store(true, Ordering::Relaxed);
            p.stop = Arc::default();
            p.turn += 1;
            p.looking = true;
            p.sources.clear();
            (p.turn, Arc::clone(&p.stop))
        });
        self.show_import_page();
        self.refresh_last_import();
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let found = service.import_sources();
            let sources: Vec<Source> = found
                .iter()
                .map(|f| Source {
                    found: f.clone(),
                    running: service.import_source_running(f.app),
                    read: None,
                })
                .collect();
            later(move |p| {
                PAGE.with_borrow_mut(|page| {
                    if page.turn == turn {
                        page.sources = sources;
                        page.looking = false;
                    }
                });
                p.show_import_page();
            });
            for (i, one) in found.into_iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let read = service
                    .import_read(&one, &stop)
                    .map_err(|e| read_error_text(&e, one.app));
                later(move |p| {
                    PAGE.with_borrow_mut(|page| {
                        if page.turn == turn
                            && let Some(source) = page.sources.get_mut(i)
                        {
                            source.read = Some(read);
                        }
                    });
                    p.show_import_page();
                });
            }
        });
    }

    fn show_import_page(&self) {
        let Some(w) = self.settings_window() else { return };
        let s = ImportState::get(&w);
        PAGE.with_borrow(|p| {
            let rows: Vec<ImportSource> = p.sources.iter().map(row).collect();
            s.set_sources(ModelRc::new(VecModel::from(rows)));
            s.set_looking(p.looking);
            s.set_message(p.message.as_str().into());
            let (last, broken) = p.last.clone().unwrap_or_default();
            s.set_last(last.into());
            s.set_last_broken(broken);
            s.set_undone(p.undone.as_str().into());
            s.set_undoing(p.undoing);
            s.set_can_undo(!importing());
        });
    }

    /// Reads what the last import did again.
    pub(super) fn refresh_last_import(&self) {
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let last = service.last_import().map(|last| told(&last));
            later(move |p| {
                PAGE.with_borrow_mut(|page| page.last = last);
                p.show_import_page();
            });
        });
    }

    pub(super) fn import_open(self: &Rc<Self>, row: i32) {
        let source = PAGE.with_borrow(|p| {
            let source = p.sources.get(usize::try_from(row).ok()?)?;
            let import = source.read.as_ref()?.as_ref().ok()?;
            Some((source.found.clone(), Arc::clone(import)))
        });
        if let Some((found, import)) = source {
            self.open_import(found, Some(import));
        }
    }

    pub(super) fn import_pick(&self, ask: Ask) {
        let Some(w) = self.settings_window() else { return };
        let mut dialog = AsyncFileDialog::new();
        if matches!(ask, Ask::File) {
            dialog = dialog.add_filter("EF2, JSON, TXT, TORRENT", &["ef2", "json", "txt", "torrent"]);
        }
        pick(w.window(), dialog, ask, |p, path| p.import_from(&path));
    }

    pub(super) fn import_save_report(&self) {
        let Some(w) = self.settings_window() else { return };
        self.save_import_report(w.window());
    }

    pub(super) fn save_import_report(&self, over: &slint::Window) {
        let Some(text) = self.service.import_report() else {
            return;
        };
        let dialog = AsyncFileDialog::new()
            .set_file_name("saganak-import.txt")
            .add_filter("TXT", &["txt"]);
        pick(over, dialog, Ask::Save, move |p, path| {
            if let Err(e) = std::fs::write(&path, text) {
                p.import_problem(&e.to_string());
                p.import_says(e.to_string());
            }
        });
    }

    /// Shows a line under the buttons for picking by hand.
    pub(super) fn import_says(&self, message: String) {
        PAGE.with_borrow_mut(|p| p.message = message);
        self.show_import_page();
    }

    pub(super) fn import_undo(&self) {
        PAGE.with_borrow_mut(|p| p.undoing = true);
        self.show_import_page();
        self.import_undoing(None);
        let service = self.service.clone();
        self.rt.spawn(async move {
            let report = service.undo_import().await;
            later(move |p| {
                let text = report.as_ref().map_or_default(undone);
                PAGE.with_borrow_mut(|page| {
                    page.undoing = false;
                    page.undone.clone_from(&text);
                });
                p.import_undoing(Some(text));
                p.refresh_last_import();
            });
        });
    }
}
