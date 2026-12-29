//! The add form's torrent mode: a .torrent file or link, a magnet or a bare hash, its file tree and its options.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::download::{DownloadId, StorageKind, StorageTarget};
use saganak_domain::format;
use saganak_domain::torrent::filter::{Query, with_type};
use saganak_domain::torrent::names::{NameRules, check_component};
use saganak_domain::torrent::{ContentLayout, StopCondition, TorrentOrigin, TorrentSpec, layout};
use saganak_ipc::{AddMessage, Item};
use saganak_service::sendable_torrent;
use saganak_service::torrent::{AddTorrent, Existing, TorrentAddError, TorrentPreview, TorrentSource};
use saganak_torrent::lookup::{HINT_AFTER, HintFacts, LookupHint, LookupProgress, lookup_hint};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::AddView;
use super::file_rows::{Files, PRIORITIES};
use super::file_tree::Check;
use super::shorten::{self, Shorter};
use super::waiting::Same;
use crate::app::later;
use crate::app::torrent_files::PAGE;
use crate::order::Order;
use crate::selection::{Move, Pick};
use crate::{AddState, AddWindow, TorrentAddState, TorrentFileRow};

const LAYOUTS: [ContentLayout; 3] = [
    ContentLayout::Original,
    ContentLayout::Subfolder,
    ContentLayout::NoSubfolder,
];
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detected {
    Magnet(String),
    Hash(String),
    Path(PathBuf),
    Url(String),
}

/// What the form's text is, if it is a torrent.
pub fn source_of(text: &str) -> Option<Detected> {
    let t = text.trim().trim_matches('"');
    if t.is_empty() || t.contains('\n') {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("magnet:?") {
        return Some(Detected::Magnet(t.to_owned()));
    }
    let hex = t.len() == 40 && t.bytes().all(|b| b.is_ascii_hexdigit());
    let base32 = t.len() == 32
        && t.bytes()
            .all(|b| b.to_ascii_uppercase().is_ascii_uppercase() || (b'2'..=b'7').contains(&b));
    if hex || base32 {
        return Some(Detected::Hash(t.to_owned()));
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let path = lower.split(['?', '#']).next().unwrap_or_default();
        return path.ends_with(".torrent").then(|| Detected::Url(t.to_owned()));
    }
    if lower.ends_with(".torrent") {
        return Some(Detected::Path(PathBuf::from(t.strip_prefix("file:///").unwrap_or(t))));
    }
    None
}

pub struct TorrentAdd {
    detected: Detected,
    bytes: Option<Arc<Vec<u8>>>,
    preview: Option<TorrentPreview>,
    files: Option<Rc<Files>>,
    renamed: BTreeMap<u32, String>,
    lookup: Option<u64>,
    progress: Option<tokio::sync::watch::Receiver<LookupProgress>>,
    use_existing: bool,
    create_folder: bool,
    duplicate: Option<Existing>,
    /// The waiting torrents are added with this one's settings.
    with_waiting: bool,
}

impl TorrentAdd {
    fn magnet(&self) -> String {
        match &self.detected {
            Detected::Magnet(m) => m.clone(),
            Detected::Hash(h) => format!("magnet:?xt=urn:btih:{h}"),
            _ => self.preview.as_ref().map_or_default(|p| p.magnet.clone()),
        }
    }

    fn origin(&self) -> TorrentOrigin {
        match self.detected {
            Detected::Path(_) => TorrentOrigin::File,
            Detected::Url(_) => TorrentOrigin::Url,
            Detected::Magnet(_) | Detected::Hash(_) => TorrentOrigin::Magnet,
        }
    }
}

fn files_order(st: &TorrentAddState<'_>) -> Order {
    Order {
        column: st.get_file_sort(),
        descending: st.get_file_descending(),
    }
}

fn error_text(t: &saganak_i18n::Texts, e: &TorrentAddError, decimal: char) -> (String, i32, usize, bool) {
    match e {
        TorrentAddError::Duplicate(Existing::Listed(_)) => (t.get("torrent_err_duplicate_listed", &[]), 1, 0, false),
        TorrentAddError::Duplicate(Existing::Deleted(_)) => (t.get("torrent_err_duplicate_deleted", &[]), 2, 0, false),
        TorrentAddError::ExistingFiles { total, .. } => {
            (t.get("torrent_err_existing_files", &[total]), 0, *total, false)
        }
        TorrentAddError::FolderMissing(dir) => (t.get("torrent_err_folder_missing", &[dir]), 0, 0, true),
        TorrentAddError::NoSpace { needed, free } => (
            t.get(
                "torrent_err_no_space",
                &[&format::bytes(*needed, decimal), &format::bytes(*free, decimal)],
            ),
            0,
            0,
            false,
        ),
        TorrentAddError::Disabled => (t.get("torrent_err_disabled", &[]), 0, 0, false),
        TorrentAddError::TooLarge => (t.get("torrent_err_too_large", &[]), 0, 0, false),
        TorrentAddError::V2Only => (t.get("torrent_err_v2_only", &[]), 0, 0, false),
        TorrentAddError::UnsafeName(p) => (t.get("torrent_err_unsafe_name", &[&p.path]), 0, 0, false),
        TorrentAddError::DestinationClaimed(dir) => (t.get("torrent_err_claimed", &[dir]), 0, 0, false),
        TorrentAddError::NotWritable(dir) => (t.get("torrent_err_not_writable", &[dir]), 0, 0, false),
        TorrentAddError::Damaged(why) | TorrentAddError::Fetch(why) | TorrentAddError::Lookup(why) => {
            (t.get("torrent_err_other", &[why]), 0, 0, false)
        }
    }
}

fn hint_text(t: &saganak_i18n::Texts, hint: &LookupHint) -> String {
    match hint {
        LookupHint::NoTrackersNoDht => t.get("torrent_hint_no_trackers_no_dht", &[]),
        LookupHint::ProxyNoDht => t.get("torrent_hint_proxy_no_dht", &[]),
        LookupHint::AdapterDown(name) => t.get("torrent_hint_adapter_down", &[name]),
        LookupHint::NoIncoming => t.get("torrent_hint_no_incoming", &[]),
        LookupHint::Blocked => t.get("torrent_hint_blocked", &[]),
    }
}

impl AddView {
    fn base_dir(&self) -> String {
        let s = self.state.borrow();
        match (s.kind, &s.dir_ref) {
            (StorageKind::Path, Some(dir)) => dir.clone(),
            _ => self
                .settings()
                .torrent_dir
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| self.default_dir.display().to_string()),
        }
    }

    /// Switches the form to torrent mode when its text is a torrent; true while it is.
    pub(super) fn torrent_text_edited(&self, w: &AddWindow, decimal: char) -> bool {
        let a = w.global::<AddState>();
        let settings = self.settings();
        let text = self.first_torrent(w, &settings, decimal);
        let detected = settings
            .torrent_enabled
            .then(|| source_of(&text))
            .flatten()
            .filter(|d| !(settings.torrent_links_as_files && matches!(d, Detected::Url(_))));
        let Some(detected) = detected else {
            if a.get_torrent_mode() {
                self.torrent_close();
                a.set_torrent_mode(false);
            }
            return false;
        };
        if self.torrent.borrow().as_ref().is_some_and(|t| t.detected == detected) {
            return true;
        }
        self.torrent_close();
        self.debounce.stop();
        self.clear_probe(w);
        a.set_torrent_mode(true);
        a.set_link_count(1);
        a.set_start_paused(!settings.torrent_start_now);
        a.set_queue_first(!settings.torrent_start_now);
        if let Some(i) = settings
            .torrent_queue
            .as_deref()
            .and_then(|name| settings.queues.iter().position(|q| q.name == name))
        {
            a.set_queue(i32::try_from(i + 1).unwrap_or(0));
        }
        let t = w.global::<TorrentAddState>();
        t.set_phase(0);
        t.set_error(SharedString::new());
        t.set_duplicate(0);
        t.set_existing_files(0);
        t.set_folder_missing(false);
        t.set_warning(SharedString::new());
        t.set_long_paths(false);
        t.set_can_shorten(false);
        t.set_search(SharedString::new());
        t.set_renaming(-1);
        t.set_file_focus(0);
        t.set_root_name(SharedString::new());
        let apart = settings.torrent_incomplete_dir.clone().unwrap_or_default();
        t.set_apart(!apart.is_empty());
        t.set_apart_dir(apart.into());
        t.set_rows(ModelRc::default());
        t.set_layout(
            LAYOUTS
                .iter()
                .position(|l| *l == settings.torrent_content_layout)
                .map_or(1, |i| i32::try_from(i).unwrap_or(1)),
        );
        let recent: Vec<SharedString> = self
            .service
            .torrent_save_history()
            .into_iter()
            .map(SharedString::from)
            .collect();
        t.set_recent(ModelRc::new(VecModel::from(recent)));
        self.torrent.replace(Some(TorrentAdd {
            detected: detected.clone(),
            bytes: None,
            preview: None,
            files: None,
            renamed: BTreeMap::new(),
            lookup: None,
            progress: None,
            use_existing: false,
            create_folder: false,
            duplicate: None,
            with_waiting: false,
        }));
        let generation = self.generation.get();
        match detected {
            Detected::Path(path) => match std::fs::read(&path) {
                Ok(bytes) => self.torrent_bytes(Arc::new(bytes), decimal),
                Err(e) => self.torrent_failed(&TorrentAddError::Fetch(e.to_string()), decimal),
            },
            Detected::Url(url) => {
                let service = self.service.clone();
                let options = self.form(w).options(&settings.user_agents);
                self.rt.spawn(async move {
                    let got = service.fetch_torrent(&url, &options).await;
                    later(move |p| p.adding().torrent_fetched(generation, got.map(Arc::new), decimal));
                });
            }
            Detected::Magnet(_) | Detected::Hash(_) => self.torrent_start_lookup(generation, decimal),
        }
        true
    }

    fn torrent_fetched(&self, generation: u64, got: Result<Arc<Vec<u8>>, TorrentAddError>, decimal: char) {
        if generation != self.generation.get() {
            return;
        }
        match got {
            Ok(bytes) => self.torrent_bytes(bytes, decimal),
            Err(e) => self.torrent_failed(&e, decimal),
        }
    }

    fn torrent_start_lookup(&self, generation: u64, decimal: char) {
        let Some(magnet) = self.torrent.borrow().as_ref().map(TorrentAdd::magnet) else {
            return;
        };
        match self.service.torrent_lookup(&magnet) {
            Ok(handle) => {
                if let Some(t) = self.torrent.borrow_mut().as_mut() {
                    t.lookup = Some(handle.request);
                    t.progress = Some(handle.progress);
                }
                if let Some(w) = self.window() {
                    w.global::<TorrentAddState>().set_phase(1);
                }
                self.torrent_tick();
                self.torrent_timer
                    .start(slint::TimerMode::Repeated, Duration::from_millis(500), || {
                        crate::app::with_adding(AddView::torrent_tick);
                    });
                let result = handle.result;
                self.rt.spawn(async move {
                    let Ok(got) = result.await else { return };
                    later(move |p| p.adding().torrent_fetched(generation, got, decimal));
                });
            }
            Err(e) => self.torrent_failed(&e, decimal),
        }
    }

    fn torrent_tick(&self) {
        let Some(w) = self.window() else { return };
        let Some(p) = self
            .torrent
            .borrow()
            .as_ref()
            .and_then(|t| t.progress.as_ref().map(|r| *r.borrow()))
        else {
            return;
        };
        let texts = saganak_i18n::texts();
        let settings = self.settings();
        let st = w.global::<TorrentAddState>();
        st.set_lookup_line(
            texts
                .get(
                    "torrent_lookup_line",
                    &[&(p.elapsed_ms / 1000), &p.trackers, &p.dht_nodes, &p.peers_seen],
                )
                .into(),
        );
        let facts = HintFacts {
            dht: settings.torrent_dht,
            proxy: matches!(
                settings.proxy_mode,
                saganak_domain::settings::ProxyMode::Manual | saganak_domain::settings::ProxyMode::Pac
            ),
            adapter_down: settings
                .torrent_bind_adapter
                .filter(|name| cfg!(target_os = "linux") && saganak_net::iface::index_when_up(name).is_none()),
            incoming_seen: self.service.torrent_status().is_some_and(|s| s.incoming_seen),
        };
        st.set_lookup_hint(
            lookup_hint(&p, &facts, HINT_AFTER)
                .map_or_default(|h| hint_text(&texts, &h))
                .into(),
        );
    }

    fn torrent_bytes(&self, bytes: Arc<Vec<u8>>, decimal: char) {
        self.torrent_timer.stop();
        let preview = match self.service.preview_torrent(&bytes) {
            Ok(p) => p,
            Err(e) => {
                self.torrent_failed(&e, decimal);
                return;
            }
        };
        let Some(w) = self.window() else { return };
        let texts = saganak_i18n::texts();
        let meta = Arc::clone(&preview.meta);
        let files = Rc::new(Files::new(&meta.files, preview.priorities.clone(), decimal));
        let st = w.global::<TorrentAddState>();
        files.sort(files_order(&st));
        st.set_name(meta.name.as_str().into());
        let count = meta.files.iter().filter(|f| !f.padding).count();
        let hash = meta.hash.key();
        st.set_facts(
            texts
                .get(
                    "torrent_facts",
                    &[
                        &format::bytes(meta.total, decimal),
                        &count,
                        &&hash[..hash.len().min(12)],
                    ],
                )
                .into(),
        );
        st.set_info_size(format::bytes(meta.total, decimal).into());
        st.set_info_files(count.to_string().into());
        st.set_info_hash(hash.as_str().into());
        st.set_info_private(meta.private);
        st.set_info_comment(meta.comment.clone().unwrap_or_default().into());
        let names = crate::calendar::Names::new(&texts);
        st.set_info_date(
            meta.creation_date
                .and_then(|s| crate::calendar::local(s.saturating_mul(1000)))
                .map_or_else(String::new, |z| names.medium(z.date()))
                .into(),
        );
        st.set_rows(ModelRc::from(Rc::clone(&files) as Rc<dyn Model<Data = TorrentFileRow>>));
        let duplicate = preview.existing;
        if let Some(t) = self.torrent.borrow_mut().as_mut() {
            t.bytes = Some(bytes);
            t.files = Some(files);
            t.preview = Some(preview);
            t.lookup = None;
            t.progress = None;
            t.duplicate = duplicate;
        }
        if let Some(existing) = duplicate {
            self.torrent_failed(&TorrentAddError::Duplicate(existing), decimal);
        }
        st.set_phase(2);
        self.torrent_refresh();
    }

    fn torrent_failed(&self, e: &TorrentAddError, decimal: char) {
        self.torrent_timer.stop();
        let Some(w) = self.window() else { return };
        let (text, duplicate, existing, missing) = error_text(&saganak_i18n::texts(), e, decimal);
        let st = w.global::<TorrentAddState>();
        st.set_error(text.into());
        st.set_duplicate(duplicate);
        st.set_existing_files(i32::try_from(existing).unwrap_or(i32::MAX));
        st.set_folder_missing(missing);
        if let TorrentAddError::Duplicate(existing) = e
            && let Some(t) = self.torrent.borrow_mut().as_mut()
        {
            t.duplicate = Some(*existing);
        }
        if st.get_phase() < 2 && duplicate == 0 {
            st.set_phase(3);
        }
    }

    fn spec(st: &TorrentAddState<'_>) -> TorrentSpec {
        TorrentSpec {
            layout: usize::try_from(st.get_layout())
                .ok()
                .and_then(|i| LAYOUTS.get(i).copied())
                .unwrap_or_default(),
            root_name: Some(st.get_root_name().to_string()).filter(|n| !n.trim().is_empty()),
            ..TorrentSpec::default()
        }
    }

    pub fn torrent_refresh_view(&self) {
        self.torrent_refresh();
    }

    /// The selection line, the free space, "Files go to" and the name check.
    fn torrent_refresh(&self) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentAddState>();
        let texts = saganak_i18n::texts();
        let tor = self.torrent.borrow();
        let Some(t) = tor.as_ref() else { return };
        let (Some(files), Some(preview)) = (&t.files, &t.preview) else {
            return;
        };
        let decimal = files.decimal;
        let summary = files.tree.borrow().summary(&files.prio.borrow());
        let base = self.base_dir();
        let free = self.service.free_space(std::path::Path::new(&base));
        let no_room = free.is_some_and(|f| summary.selected_bytes > f);
        let line = texts.get(
            "torrent_selection",
            &[
                &summary.selected_files,
                &summary.files,
                &format::bytes(summary.selected_bytes, decimal),
                &free.map_or_else(|| "?".to_owned(), |f| format::bytes(f, decimal)),
            ],
        );
        st.set_selection(line.into());
        st.set_info_free(free.map_or_else(String::new, |f| format::bytes(f, decimal)).into());
        st.set_no_room(no_room);
        st.set_nothing_selected(summary.selected_files == 0);
        let spec = Self::spec(&st);
        st.set_goes_to(layout::preview(&preview.meta, &spec, &base).into());
        let problem = spec
            .root_name
            .as_deref()
            .and_then(|n| check_component(n, &NameRules::for_this_system()).err())
            .map_or_else(SharedString::new, |_| texts.get("torrent_bad_name", &[]).into());
        st.set_name_problem(problem);
        let long = cfg!(windows) && shorten::longest(&preview.meta, &spec, &t.renamed, &base) > shorten::MAX_PATH;
        st.set_long_paths(long);
        st.set_can_shorten(
            long && shorten::shorter(&preview.meta, &spec, &t.renamed, &base, shorten::MAX_PATH).is_some(),
        );
        files.changed();
    }

    pub fn torrent_shorten(&self) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentAddState>();
        let base = self.base_dir();
        let found = self.torrent.borrow().as_ref().and_then(|t| {
            let meta = &t.preview.as_ref()?.meta;
            shorten::shorter(meta, &Self::spec(&st), &t.renamed, &base, shorten::MAX_PATH)
        });
        match found {
            Some(Shorter::Folder(name)) => st.set_root_name(name.into()),
            Some(Shorter::NoFolder) => {
                let flat = LAYOUTS.iter().position(|l| *l == ContentLayout::NoSubfolder);
                st.set_layout(flat.and_then(|i| i32::try_from(i).ok()).unwrap_or(2));
            }
            None => return,
        }
        self.torrent_refresh();
    }

    fn with_files(&self, f: impl FnOnce(&Files)) {
        let files = self.torrent.borrow().as_ref().and_then(|t| t.files.clone());
        if let Some(files) = files {
            f(&files);
            self.torrent_refresh();
        }
    }

    pub fn torrent_toggle(&self, node: i32, on: bool) {
        let Ok(node) = u32::try_from(node) else { return };
        self.with_files(|f| {
            let chosen = f.selection.borrow().selected.clone();
            let nodes = if chosen.contains(&node) { chosen } else { [node].into() };
            let tree = f.tree.borrow();
            for n in nodes {
                tree.toggle(n, on, &f.filter.borrow(), &mut f.prio.borrow_mut());
            }
        });
    }

    /// Sets the priority of the chosen files.
    pub fn torrent_priority(&self, priority: i32) {
        let Some(p) = usize::try_from(priority).ok().and_then(|i| PRIORITIES.get(i)) else {
            return;
        };
        self.with_files(|f| {
            let tree = f.tree.borrow();
            for n in &f.selection.borrow().selected {
                tree.set_priority(*n, *p, &f.filter.borrow(), &mut f.prio.borrow_mut());
            }
        });
    }

    pub fn torrent_file_clicked(&self, node: i32, ctrl: bool, shift: bool) {
        let Ok(node) = u32::try_from(node) else { return };
        self.torrent_select(|f, order| f.selection.borrow_mut().pick(order, node, Pick::of(ctrl, shift)));
    }

    /// A menu on a file that isn't chosen is about that file alone.
    pub fn torrent_file_menu(&self, node: i32) {
        let Ok(node) = u32::try_from(node) else { return };
        self.torrent_select(|f, order| {
            let mut selection = f.selection.borrow_mut();
            if !selection.selected.contains(&node) {
                selection.pick(order, node, Pick::Only);
            }
        });
    }

    /// Changes which rows are chosen, and says where the focused one is.
    fn torrent_select(&self, change: impl FnOnce(&Files, &[u32])) {
        let files = self.torrent.borrow().as_ref().and_then(|t| t.files.clone());
        let (Some(files), Some(w)) = (files, self.window()) else {
            return;
        };
        let order = files.order();
        change(&files, &order);
        files.repaint();
        let focus = files.selection.borrow().focus;
        if let Some(row) = order.iter().position(|n| Some(*n) == focus) {
            w.global::<TorrentAddState>()
                .set_file_focus(i32::try_from(row).unwrap_or(0));
        }
    }

    pub fn torrent_file_key(&self, key: i32, ctrl: bool, shift: bool) {
        let files = self.torrent.borrow().as_ref().and_then(|t| t.files.clone());
        let (Some(files), Some(w)) = (files, self.window()) else {
            return;
        };
        let to = match key {
            0 => Some(Move::Up),
            1 => Some(Move::Down),
            2 => Some(Move::PageUp(PAGE)),
            3 => Some(Move::PageDown(PAGE)),
            4 => Some(Move::Home),
            5 => Some(Move::End),
            _ => None,
        };
        let focus = files.selection.borrow().focus;
        let id = |node: u32| i32::try_from(node).unwrap_or(-1);
        match (key, to, focus) {
            (_, Some(to), _) => self.torrent_select(|f, order| {
                f.selection.borrow_mut().step(order, to, shift, ctrl);
            }),
            (6, _, Some(node)) => {
                let check = files
                    .tree
                    .borrow()
                    .check_of(node, &files.filter.borrow(), &files.prio.borrow());
                self.torrent_toggle(id(node), check != Check::On);
            }
            (7, _, Some(node)) => {
                let parent = {
                    let tree = files.tree.borrow();
                    if tree.is_open(node) { None } else { tree.parent_of(node) }
                };
                match parent {
                    Some(p) => self.torrent_select(|f, order| f.selection.borrow_mut().pick(order, p, Pick::Only)),
                    None => self.torrent_expand(id(node), false),
                }
            }
            (8, _, Some(node)) => self.torrent_expand(id(node), true),
            (9 | 11, _, Some(node)) => w.global::<TorrentAddState>().set_renaming(id(node)),
            (10, ..) => self.torrent_select(|f, order| f.selection.borrow_mut().all(order)),
            _ => {}
        }
        let st = w.global::<TorrentAddState>();
        st.set_file_reveal(st.get_file_reveal().wrapping_add(1));
    }

    pub fn torrent_expand(&self, node: i32, open: bool) {
        let Ok(node) = u32::try_from(node) else { return };
        self.with_files(|f| f.tree.borrow_mut().expand(node, open));
    }

    pub fn torrent_search(&self) {
        let Some(w) = self.window() else { return };
        let query = Query::parse(&w.global::<TorrentAddState>().get_search());
        self.with_files(|f| {
            *f.filter.borrow_mut() = query;
            f.arrange();
        });
    }

    /// A click on a title of the file table.
    pub fn torrent_sort(&self, column: i32) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentAddState>();
        let order = files_order(&st).flipped(column, column > 0);
        st.set_file_sort(order.column);
        st.set_file_descending(order.descending);
        if let Some(files) = self.torrent.borrow().as_ref().and_then(|t| t.files.as_ref()) {
            files.sort(order);
        }
        self.torrent_select(|_, _| ());
    }

    pub fn torrent_search_type(&self, kind: &str) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentAddState>();
        st.set_search(with_type(&st.get_search(), kind).into());
        self.torrent_search();
    }

    pub fn torrent_select_shown(&self, on: bool) {
        self.with_files(|f| {
            let filter = f.filter.borrow().clone();
            f.tree.borrow().select_shown(&filter, on, &mut f.prio.borrow_mut());
        });
    }

    pub fn torrent_invert(&self) {
        self.with_files(|f| f.tree.borrow().invert(&mut f.prio.borrow_mut()));
    }

    pub fn torrent_rename(&self, node: i32, name: &str) {
        let Some(w) = self.window() else { return };
        let st = w.global::<TorrentAddState>();
        st.set_renaming(-1);
        let Ok(node) = u32::try_from(node) else { return };
        let files = self.torrent.borrow().as_ref().and_then(|t| t.files.clone());
        let Some(files) = files else { return };
        let result = files
            .tree
            .borrow_mut()
            .rename(node, name.trim(), &NameRules::for_this_system());
        match result {
            Ok(changed) => {
                if let Some(t) = self.torrent.borrow_mut().as_mut() {
                    t.renamed.extend(changed);
                }
                st.set_warning(SharedString::new());
            }
            Err(_) => st.set_warning(saganak_i18n::texts().get("torrent_bad_name", &[]).into()),
        }
        self.torrent_refresh();
    }

    pub fn torrent_pick_recent(&self, index: i32) {
        let Some(dir) = usize::try_from(index)
            .ok()
            .and_then(|i| self.service.torrent_save_history().get(i).cloned())
        else {
            return;
        };
        {
            let mut s = self.state.borrow_mut();
            s.kind = StorageKind::Path;
            s.dir_ref = Some(dir);
        }
        if let Some(w) = self.window() {
            self.show_location(&w);
        }
        self.torrent_refresh();
    }

    pub fn torrent_stop_lookup(&self) {
        self.torrent_timer.stop();
        let request = self.torrent.borrow_mut().as_mut().and_then(|t| t.lookup.take());
        if let Some(request) = request {
            let service = self.service.clone();
            self.rt
                .spawn(async move { service.cancel_torrent_lookup(request).await });
        }
        let texts = saganak_i18n::texts();
        if let Some(w) = self.window() {
            let st = w.global::<TorrentAddState>();
            st.set_error(texts.get("torrent_lookup_stopped", &[]).into());
            st.set_phase(3);
        }
    }

    pub fn torrent_show_duplicate(&self) {
        let Some(existing) = self.torrent.borrow().as_ref().and_then(|t| t.duplicate) else {
            return;
        };
        self.answered();
        self.close();
        match existing {
            Existing::Listed(id) => later(move |p| p.show_download(id)),
            Existing::Deleted(id) => {
                let service = self.service.clone();
                self.rt.spawn(async move {
                    let back: Vec<DownloadId> = service.restore(&[id]).await;
                    if let Some(id) = back.first().copied() {
                        later(move |p| p.show_download(id));
                    }
                });
            }
        }
    }

    pub fn torrent_use_existing(&self) {
        if let Some(t) = self.torrent.borrow_mut().as_mut() {
            t.use_existing = true;
        }
        self.torrent_send(false);
    }

    pub fn torrent_create_folder(&self) {
        if let Some(t) = self.torrent.borrow_mut().as_mut() {
            t.create_folder = true;
        }
        self.torrent_send(false);
    }

    pub fn torrent_without_waiting(&self) {
        self.torrent_send(true);
    }

    /// Sends the torrent when the form is in torrent mode; true if it was.
    pub(super) fn torrent_submit(&self) -> bool {
        let Some(w) = self.window() else { return false };
        if !w.global::<AddState>().get_torrent_mode() {
            return false;
        }
        self.torrent_send(false);
        true
    }

    /// Adds this torrent, and once it is in the list the waiting ones with the same settings.
    pub fn torrent_submit_all(&self) {
        if let Some(t) = self.torrent.borrow_mut().as_mut() {
            t.with_waiting = true;
        }
        self.torrent_send(false);
    }

    pub(super) fn torrent_message(&self) -> Option<AddMessage> {
        let tor = self.torrent.borrow();
        let t = tor.as_ref()?;
        let url = match &t.detected {
            Detected::Url(url) if t.preview.is_none() => url.clone(),
            _ => t.magnet(),
        };
        let item = Item {
            url,
            torrent: t.bytes.as_ref().and_then(|b| sendable_torrent(b)),
            ..Item::default()
        };
        (!item.url.is_empty()).then(|| AddMessage {
            items: vec![item],
            ..AddMessage::default()
        })
    }

    fn torrent_send(&self, without_waiting: bool) {
        let Some(w) = self.window() else { return };
        let a = w.global::<AddState>();
        let st = w.global::<TorrentAddState>();
        let settings = self.settings();
        let spec = Self::spec(&st);
        let tor = self.torrent.borrow();
        let Some(t) = tor.as_ref() else { return };
        let (source, priorities, renamed) = if without_waiting {
            (TorrentSource::Magnet(t.magnet()), Vec::new(), BTreeMap::new())
        } else {
            let (Some(bytes), Some(files)) = (&t.bytes, &t.files) else {
                return;
            };
            (
                TorrentSource::File(bytes.to_vec()),
                files.prio.borrow().clone(),
                t.renamed.clone(),
            )
        };
        let s = self.state.borrow();
        let add = AddTorrent {
            source,
            priorities,
            renamed,
            root_name: spec.root_name.clone(),
            layout: spec.layout,
            storage: StorageTarget {
                kind: s.kind,
                dir_ref: s.dir_ref.clone(),
                sub_dir: None,
                category_subfolder: false,
                own_folder: false,
            },
            incomplete_dir: settings.torrent_incomplete_dir.clone().filter(|_| st.get_apart()),
            queue: usize::try_from(a.get_queue())
                .ok()
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| settings.queues.get(i))
                .map(|q| q.name.clone()),
            start: !a.get_start_paused(),
            top_of_queue: false,
            use_existing: t.use_existing,
            create_folder: t.create_folder,
            scheduled_at: s.schedule_at,
            origin: t.origin(),
            stop_after: StopCondition::default(),
        };
        let same = t.with_waiting.then(|| Same::of(&add));
        let generation = self.generation.get();
        let decimal = t.files.as_ref().map_or('.', |f| f.decimal);
        let dir = self.base_dir();
        let request = s.incoming;
        drop(s);
        drop(tor);
        let service = self.service.clone();
        self.rt.spawn(async move {
            let result = service.add_torrent(add).await.map(|_| ());
            if let (Ok(()), Some(id)) = (&result, request) {
                service.finish_request(id);
            }
            later(move |p| p.adding().torrent_added(generation, result, &dir, same, decimal));
        });
    }

    fn torrent_added(
        &self,
        generation: u64,
        result: Result<(), TorrentAddError>,
        dir: &str,
        same: Option<Same>,
        decimal: char,
    ) {
        if generation != self.generation.get() {
            return;
        }
        match result {
            Ok(()) => {
                self.service.remember_torrent_dir(dir);
                later(|p| p.maybe_ask_torrent_links());
                if let Some(same) = same {
                    self.add_waiting(&same);
                }
                self.close();
            }
            Err(e) => {
                if let Some(t) = self.torrent.borrow_mut().as_mut() {
                    t.with_waiting = false;
                }
                self.torrent_failed(&e, decimal);
            }
        }
    }

    /// Leaves torrent mode: a running lookup is stopped and its lease let go.
    pub(super) fn torrent_close(&self) {
        self.torrent_timer.stop();
        let old = self.torrent.borrow_mut().take();
        if let Some(request) = old.and_then(|t| t.lookup) {
            let service = self.service.clone();
            self.rt
                .spawn(async move { service.cancel_torrent_lookup(request).await });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torrents_are_told_apart_from_other_links() {
        let hash = "c12fe1c06bba254a9dc9f519b335aa7c1367a88a";
        for (text, want) in [
            (
                "magnet:?xt=urn:btih:abc",
                Some(Detected::Magnet("magnet:?xt=urn:btih:abc".into())),
            ),
            (hash, Some(Detected::Hash(hash.into()))),
            (
                "MFRGGZDFMZTWQ2LKNNWG23TPOBYXE43U",
                Some(Detected::Hash("MFRGGZDFMZTWQ2LKNNWG23TPOBYXE43U".into())),
            ),
            (
                "https://x.org/a.torrent?key=1",
                Some(Detected::Url("https://x.org/a.torrent?key=1".into())),
            ),
            (
                r#""C:\Users\me\a.torrent""#,
                Some(Detected::Path(PathBuf::from(r"C:\Users\me\a.torrent"))),
            ),
            ("https://x.org/page.html", None),
            ("https://x.org/a.torrent\nhttps://x.org/b.torrent", None),
            ("hello", None),
        ] {
            assert_eq!(source_of(text), want, "{text}");
        }
    }
}
