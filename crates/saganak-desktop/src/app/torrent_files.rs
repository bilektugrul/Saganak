//! The Files tab of a torrent's details.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::format;
use saganak_domain::torrent::filter::{Query, with_type};
use saganak_domain::torrent::names::{NameProblemKind, NameRules};
use saganak_domain::torrent::{FileDone, FilePriority, RelPath, TorrentFile};
use saganak_i18n::texts;
use saganak_service::torrent::FileRow;
use slint::{ComponentHandle, Model, ModelRc, SharedString};
use tokio::sync::mpsc;

use super::table::RESORT_EVERY;
use super::{Presenter, later};
use crate::adding::file_rows::{Files, PRIORITIES};
use crate::adding::file_tree::Check;
use crate::order::Order;
use crate::platform::{open_file, show_in_folder};
use crate::selection::{Move, Pick};
use crate::{AppWindow, TorrentDetailState, TorrentFileRow};

/// Rows a Page Up or Page Down moves.
pub const PAGE: usize = 11;

type Changes = Vec<(u32, FilePriority)>;

pub struct FilesTab {
    files: Rc<Files>,
    /// Paths from the save folder on, and which files are finished.
    paths: Vec<Option<String>>,
    done: Vec<bool>,
    /// What the service was told last.
    applied: Vec<FilePriority>,
    status: Status,
    seen: Option<Arc<[u64]>>,
    /// When the files were last put in order.
    arranged: Instant,
    changes: mpsc::UnboundedSender<Changes>,
}

/// The files by their index in the torrent; those left out of the list become padding.
fn by_index(rows: &[FileRow]) -> Vec<TorrentFile> {
    let count = rows.iter().map(|r| r.index as usize + 1).max().unwrap_or(0);
    let hidden = TorrentFile {
        path: RelPath::from_parts(&[""]),
        size: 0,
        offset: 0,
        attr: None,
        padding: true,
    };
    let mut files = vec![hidden; count];
    for r in rows {
        let parts: Vec<&str> = r.path.split('/').collect();
        files[r.index as usize] = TorrentFile {
            path: RelPath::from_parts(&parts),
            size: r.size,
            offset: 0,
            attr: None,
            padding: false,
        };
    }
    files
}

fn files_order(st: &TorrentDetailState<'_>) -> Order {
    Order {
        column: st.get_file_sort(),
        descending: st.get_file_descending(),
    }
}

impl FilesTab {
    fn take(&mut self, rows: &[FileRow]) {
        let mut have = vec![0; self.paths.len()];
        for r in rows {
            let i = r.index as usize;
            self.done[i] = r.done != FileDone::NotDone;
            self.applied[i] = r.priority;
            have[i] = if self.done[i] { r.size } else { 0 };
        }
        self.files.prio.borrow_mut().clone_from(&self.applied);
        self.files.tree.borrow().priorities_changed(&self.applied);
        *self.files.have.borrow_mut() = have;
    }
}

impl Presenter {
    pub(super) fn load_torrent_files(&self, w: &AppWindow, d: &Download) {
        let st = w.global::<TorrentDetailState>();
        st.set_file_search(SharedString::new());
        st.set_renaming(-1);
        let Ok(rows) = self.service.torrent_files(d.id) else {
            st.set_files_known(false);
            st.set_file_rows(ModelRc::default());
            return;
        };
        let (changes, mut waiting) = mpsc::unbounded_channel::<Changes>();
        let (service, id) = (self.service.clone(), d.id);
        self.rt.spawn(async move {
            while let Some(changes) = waiting.recv().await {
                if service.set_file_priorities(id, &changes).await.is_err() {
                    later(move |p| p.reload_torrent_files(id));
                }
            }
        });
        let list = by_index(&rows);
        let count = list.len();
        let mut paths = vec![None; count];
        for r in &rows {
            paths[r.index as usize] = Some(r.path.clone());
        }
        let prio = vec![FilePriority::Normal; count];
        let mut tab = FilesTab {
            files: Rc::new(Files::new(&list, prio.clone(), self.decimal())),
            paths,
            done: vec![false; count],
            applied: prio,
            status: d.status,
            seen: None,
            arranged: Instant::now(),
            changes,
        };
        tab.take(&rows);
        tab.files.sort(files_order(&st));
        st.set_files_known(true);
        st.set_file_rows(ModelRc::from(
            Rc::clone(&tab.files) as Rc<dyn Model<Data = TorrentFileRow>>
        ));
        self.tabs.borrow_mut().files = Some(tab);
        self.torrent_files_summary(w);
    }

    fn reload_torrent_files(&self, id: DownloadId) {
        let Ok(rows) = self.service.torrent_files(id) else {
            return;
        };
        if self.selected() != Some(id) {
            return;
        }
        if let Some(tab) = self.tabs.borrow_mut().files.as_mut() {
            tab.take(&rows);
            tab.seen = None;
            tab.files.repaint();
        }
        if let Some(w) = self.window() {
            self.torrent_files_summary(&w);
        }
    }

    pub(super) fn update_torrent_files(&self, w: &AppWindow, d: &Download) {
        let status = self.tabs.borrow().files.as_ref().map(|t| t.status);
        let Some(status) = status else {
            if d.torrent.as_ref().is_some_and(|t| t.files > 0) {
                self.load_torrent_files(w, d);
            }
            return;
        };
        if status != d.status {
            if let Some(tab) = self.tabs.borrow_mut().files.as_mut() {
                tab.status = d.status;
            }
            self.reload_torrent_files(d.id);
        }
        let Some(have) = self.service.torrent_file_progress(d.id) else {
            return;
        };
        let mut tabs = self.tabs.borrow_mut();
        let Some(tab) = tabs.files.as_mut() else { return };
        if tab.seen.as_ref().is_some_and(|seen| Arc::ptr_eq(seen, &have)) {
            return;
        }
        for (i, done) in tab.done.iter_mut().enumerate() {
            let size = tab.files.tree.borrow().size_of_file(i);
            *done |= size.is_some_and(|s| have.get(i).is_some_and(|h| *h >= s));
        }
        *tab.files.have.borrow_mut() = have.to_vec();
        tab.seen = Some(have);
        let st = w.global::<TorrentDetailState>();
        // A row that moves would lose the name being typed into it.
        let moves =
            tab.files.is_sorted_by_progress() && tab.arranged.elapsed() >= RESORT_EVERY && st.get_renaming() < 0;
        if moves {
            tab.files.arrange();
            tab.arranged = Instant::now();
        }
        tab.files.repaint();
        if moves && let Some(row) = tab.files.focused_row() {
            st.set_file_focus(row);
        }
    }

    /// A click on a title of the files.
    pub(super) fn sort_torrent_files(&self, column: i32) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentDetailState>();
        let order = files_order(&st).flipped(column, column > 0);
        st.set_file_sort(order.column);
        st.set_file_descending(order.descending);
        let mut tabs = self.tabs.borrow_mut();
        let Some(tab) = tabs.files.as_mut() else { return };
        tab.files.sort(order);
        tab.arranged = Instant::now();
        tab.files.repaint();
        if let Some(row) = tab.files.focused_row() {
            st.set_file_focus(row);
        }
    }

    fn torrent_files_summary(&self, w: &AppWindow) {
        let tabs = self.tabs.borrow();
        let Some(tab) = tabs.files.as_ref() else { return };
        let s = tab.files.tree.borrow().summary(&tab.files.prio.borrow());
        let line = texts().get(
            "torrent_files_line",
            &[
                &s.selected_files,
                &s.files,
                &format::bytes(s.selected_bytes, tab.files.decimal),
            ],
        );
        w.global::<TorrentDetailState>().set_file_summary(line.into());
    }

    /// Runs `f` on the files, then sends what it changed to the service.
    fn with_torrent_files(&self, f: impl FnOnce(&Files)) {
        let Some(w) = self.window() else { return };
        {
            let mut tabs = self.tabs.borrow_mut();
            let Some(tab) = tabs.files.as_mut() else { return };
            f(&tab.files);
            let prio = tab.files.prio.borrow();
            let changes: Changes = (0u32..)
                .zip(prio.iter().zip(&tab.applied))
                .filter(|(i, (now, before))| now != before && tab.paths[*i as usize].is_some())
                .map(|(i, (now, _))| (i, *now))
                .collect();
            if !changes.is_empty() {
                tab.applied.clone_from(&prio);
                let _ = tab.changes.send(changes);
            }
            drop(prio);
            tab.files.repaint();
        }
        self.torrent_files_summary(&w);
    }

    pub(super) fn torrent_files_search(&self) {
        let Some(w) = self.window() else { return };
        let query = Query::parse(&w.global::<TorrentDetailState>().get_file_search());
        self.with_torrent_files(|f| {
            *f.filter.borrow_mut() = query;
            f.arrange();
            f.changed();
        });
    }

    pub(super) fn torrent_files_type(&self, kind: &str) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentDetailState>();
        st.set_file_search(with_type(&st.get_file_search(), kind).into());
        self.torrent_files_search();
    }

    pub(super) fn torrent_file_expand(&self, node: i32, open: bool) {
        let Ok(node) = u32::try_from(node) else { return };
        self.with_torrent_files(|f| {
            f.tree.borrow_mut().expand(node, open);
            f.changed();
        });
    }

    /// A tick on one of the chosen files counts for all of them.
    pub(super) fn torrent_file_toggle(&self, node: i32, on: bool) {
        let Ok(node) = u32::try_from(node) else { return };
        self.with_torrent_files(|f| {
            let chosen = f.selection.borrow().selected.clone();
            let nodes = if chosen.contains(&node) { chosen } else { [node].into() };
            let tree = f.tree.borrow();
            for n in nodes {
                tree.toggle(n, on, &f.filter.borrow(), &mut f.prio.borrow_mut());
            }
        });
    }

    pub(super) fn torrent_file_clicked(&self, node: i32, ctrl: bool, shift: bool) {
        let Ok(node) = u32::try_from(node) else { return };
        self.with_torrent_files(|f| {
            let order = f.order();
            f.selection.borrow_mut().pick(&order, node, Pick::of(ctrl, shift));
        });
    }

    /// A menu on a file that isn't chosen is about that file alone.
    pub(super) fn torrent_file_menu(&self, node: i32) {
        let Ok(node) = u32::try_from(node) else { return };
        self.with_torrent_files(|f| {
            let mut selection = f.selection.borrow_mut();
            if !selection.selected.contains(&node) {
                selection.pick(&[], node, Pick::Only);
            }
        });
        if let Some(w) = self.window() {
            let openable = self.chosen_torrent_file().is_some_and(|(_, done)| done);
            let st = w.global::<TorrentDetailState>();
            st.set_file_openable(openable);
            let waiting = self.unfinished_file();
            st.set_file_can_wait(waiting.is_some());
            st.set_file_opens_when_done(waiting.is_some_and(|(id, i)| self.service.opens_when_done(id, i)));
        }
    }

    pub(super) fn torrent_file_priority(&self, priority: i32) {
        let Some(p) = usize::try_from(priority).ok().and_then(|i| PRIORITIES.get(i)) else {
            return;
        };
        self.with_torrent_files(|f| {
            let tree = f.tree.borrow();
            for n in &f.selection.borrow().selected {
                tree.set_priority(*n, *p, &f.filter.borrow(), &mut f.prio.borrow_mut());
            }
        });
    }

    /// Where the focused file is on disk, and whether it is finished.
    fn chosen_torrent_file(&self) -> Option<(PathBuf, bool)> {
        let d = self.download(self.selected()?)?;
        let tabs = self.tabs.borrow();
        let tab = tabs.files.as_ref()?;
        let node = tab.files.selection.borrow().focus?;
        let tree = tab.files.tree.borrow();
        let single = tree.file_of(node).map(|f| f as usize);
        let file = single.or_else(|| tree.files_under(node).next())?;
        let path = tab.paths.get(file)?.as_ref()?;
        let mut full = PathBuf::from(self.location_of(&d));
        full.extend(path.split('/'));
        let done = single.is_some() && tab.done.get(file).copied().unwrap_or(false);
        Some((full, done))
    }

    /// Gives a row another name; the path it had, `None` when the name is the one it has.
    pub(super) fn rename_row(&self, node: u32, name: &str) -> Option<Result<String, NameProblemKind>> {
        let mut tabs = self.tabs.borrow_mut();
        let tab = tabs.files.as_mut()?;
        let path = tab.files.tree.borrow().path_of(node)?;
        if path.rsplit('/').next() == Some(name) {
            return None;
        }
        let renamed = tab
            .files
            .tree
            .borrow_mut()
            .rename(node, name, &NameRules::for_this_system());
        let renamed = renamed.map(|changed| {
            for (file, path) in changed {
                tab.paths[file as usize] = Some(path);
            }
            path
        });
        tab.files.changed();
        Some(renamed)
    }

    /// The focused file while it is still being downloaded.
    fn unfinished_file(&self) -> Option<(DownloadId, u32)> {
        let id = self.selected()?;
        let tabs = self.tabs.borrow();
        let tab = tabs.files.as_ref()?;
        let file = tab.files.tree.borrow().file_of(tab.files.selection.borrow().focus?)?;
        (!tab.done.get(file as usize).copied().unwrap_or(true)).then_some((id, file))
    }

    pub(super) fn torrent_file_action(&self, action: &str) {
        if action == "rename" {
            let focus = self
                .tabs
                .borrow()
                .files
                .as_ref()
                .and_then(|t| t.files.selection.borrow().focus);
            if let (Some(node), Some(w)) = (focus, self.window()) {
                w.global::<TorrentDetailState>().set_renaming(super::int(node));
            }
            return;
        }
        if action == "when-done" {
            if let Some((id, file)) = self.unfinished_file() {
                let on = !self.service.opens_when_done(id, file);
                self.service.set_open_when_done(id, file, on);
            }
            return;
        }
        let Some((path, done)) = self.chosen_torrent_file() else {
            return;
        };
        match action {
            "open" if done => open_file(&path),
            "folder" => show_in_folder(&path),
            _ => {}
        }
    }

    pub(super) fn torrent_file_activated(&self, node: i32) {
        let Ok(at) = u32::try_from(node) else { return };
        let folder = self.tabs.borrow().files.as_ref().and_then(|t| {
            let tree = t.files.tree.borrow();
            tree.file_of(at).is_none().then(|| tree.is_open(at))
        });
        match folder {
            Some(open) => self.torrent_file_expand(node, !open),
            None => self.torrent_file_action("open"),
        }
    }

    pub(super) fn torrent_file_key(&self, key: i32, ctrl: bool, shift: bool) {
        let to = match key {
            0 => Some(Move::Up),
            1 => Some(Move::Down),
            2 => Some(Move::PageUp(PAGE)),
            3 => Some(Move::PageDown(PAGE)),
            4 => Some(Move::Home),
            5 => Some(Move::End),
            _ => None,
        };
        let focus = self
            .tabs
            .borrow()
            .files
            .as_ref()
            .and_then(|t| t.files.selection.borrow().focus);
        match (key, to, focus) {
            (_, Some(to), _) => self.move_torrent_file(|f, order| {
                f.selection.borrow_mut().step(order, to, shift, ctrl);
            }),
            (6, _, Some(node)) => {
                let on = self.tabs.borrow().files.as_ref().is_some_and(|t| {
                    t.files
                        .tree
                        .borrow()
                        .check_of(node, &t.files.filter.borrow(), &t.files.prio.borrow())
                        != Check::On
                });
                self.torrent_file_toggle(super::int(node), on);
            }
            (7, _, Some(node)) => {
                let parent = self.tabs.borrow().files.as_ref().and_then(|t| {
                    let tree = t.files.tree.borrow();
                    if tree.is_open(node) { None } else { tree.parent_of(node) }
                });
                match parent {
                    Some(p) => self.move_torrent_file(|f, order| f.selection.borrow_mut().pick(order, p, Pick::Only)),
                    None => self.torrent_file_expand(super::int(node), false),
                }
            }
            (8, _, Some(node)) => self.torrent_file_expand(super::int(node), true),
            (9, _, Some(node)) => self.torrent_file_activated(super::int(node)),
            (11, ..) => self.torrent_file_action("rename"),
            (10, ..) => self.with_torrent_files(|f| f.selection.borrow_mut().all(&f.order())),
            _ => {}
        }
    }

    /// Changes the selection and brings the focused row into view.
    fn move_torrent_file(&self, change: impl FnOnce(&Files, &[u32])) {
        let mut row = None;
        self.with_torrent_files(|f| {
            let order = f.order();
            change(f, &order);
            let focus = f.selection.borrow().focus;
            row = order.iter().position(|n| Some(*n) == focus);
        });
        if let (Some(row), Some(w)) = (row, self.window()) {
            let st = w.global::<TorrentDetailState>();
            st.set_file_focus(i32::try_from(row).unwrap_or(0));
            st.set_file_reveal(st.get_file_reveal().wrapping_add(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_files_keep_the_indexes_of_the_others() {
        let row = |index, path: &str| FileRow {
            index,
            path: path.into(),
            size: 5,
            priority: FilePriority::Normal,
            done: FileDone::NotDone,
        };
        let files = by_index(&[row(0, "a/x"), row(2, "a/y")]);
        assert_eq!(
            files.iter().map(|f| f.padding).collect::<Vec<_>>(),
            [false, true, false]
        );
        let shown = Files::new(&files, vec![FilePriority::Normal; 3], '.');
        *shown.have.borrow_mut() = vec![5, 0, 0];
        let folder = shown.row_data(0).unwrap();
        assert_eq!((folder.name.as_str(), folder.progress), ("a", 0.5));
        assert_eq!(shown.row_data(2).unwrap().progress, 0.0);
    }
}
