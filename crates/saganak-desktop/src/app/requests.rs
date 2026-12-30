//! The incoming requests page: shows what waits and what was answered, and carries out the answers.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use saganak_domain::download::StorageKind;
use saganak_domain::files;
use saganak_domain::requests::{IncomingRequest, RequestId, RequestKind, RequestState, SenderKind};
use saganak_i18n::{Texts, texts};
use saganak_service::requests::UNDO_MS;
use saganak_service::{AcceptHow, AcceptQueue, Accepted, OfferedFile, RequestPayload};
use slint::{ComponentHandle, Global, Model, ModelRc, SharedString, VecModel};

use super::pick::{Ask, pick};
use super::undo::{SnackAction, WAIT};
use super::{Presenter, keep_rows, later};
use crate::adding::{Request, now_ms};
use crate::calendar::{self, Names};
use crate::selection::{Move, Pick, Selection};
use crate::{AnsweredRow, RequestRow, RequestsState, list};

/// How many links of a request are named before and after it is unfolded.
const FOLDED: usize = 3;
const UNFOLDED: usize = 200;

/// What a request carries, as far as its card tells.
#[derive(Clone, Default)]
pub struct Links {
    pub received_at: i64,
    pub names: Vec<String>,
    /// The address of a single link.
    pub url: Option<String>,
    /// The size of the files a device offers; `names` has them with their own.
    pub size: Option<String>,
}

impl Links {
    fn of(received_at: i64, payload: &RequestPayload, bytes: impl Fn(u64) -> String) -> Self {
        if let Some(offer) = &payload.offer {
            let named = |f: &OfferedFile| format!("{} · {}", f.name, bytes(f.size));
            return Self {
                received_at,
                names: offer.files.iter().map(named).collect(),
                url: None,
                size: Some(bytes(offer.files.iter().map(|f| f.size).sum())),
            };
        }
        let single = payload.add.items.len() == 1;
        Self {
            received_at,
            names: if single { Vec::new() } else { payload.names(UNFOLDED) },
            url: single.then(|| payload.add.items[0].url.clone()),
            size: None,
        }
    }
}

#[derive(Default)]
struct Page {
    links: BTreeMap<RequestId, Links>,
    unfolded: BTreeSet<RequestId>,
    /// The waiting requests in the order they are shown.
    order: Vec<RequestId>,
    /// Which of them are chosen.
    selection: Selection<RequestId>,
    /// When the page opened by itself, or another key was pressed soon after that.
    guard: Option<Instant>,
    /// The page opened by itself, so the last answer goes back to the downloads.
    go_back: bool,
    /// How many bytes more the files of a request need than there is room for.
    no_room: BTreeMap<RequestId, u64>,
    /// When the free space was read.
    place_read: Option<Instant>,
    /// The offer whose options are open, and the folder chosen for it.
    options: Option<(RequestId, Option<PathBuf>)>,
}

/// What the page tells about the last answer.
#[derive(Default)]
struct Notice {
    text: String,
    /// The rejected requests that Undo brings back.
    undo: Vec<RequestId>,
    timer: Option<slint::Timer>,
}

fn can_undo() -> bool {
    NOTICE.with_borrow(|n| !n.undo.is_empty())
}

/// How long the free space that was read is good for.
const PLACE_KEPT: Duration = Duration::from_secs(10);

/// How long Enter and Delete do nothing after the page opened by itself, as they may have been meant for what the person
/// was typing.
const GUARD: Duration = Duration::from_millis(500);

fn guarded(since: Option<Instant>, now: Instant) -> bool {
    since.is_some_and(|s| now.saturating_duration_since(s) < GUARD)
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::default();
    static NOTICE: RefCell<Notice> = RefCell::default();
}

fn ui_id(id: RequestId) -> i32 {
    i32::try_from(id.0).unwrap_or(-1)
}

pub(super) fn id_of(id: i32) -> RequestId {
    RequestId(i64::from(id))
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// The address that makes the extension leave the download to the browser; it knows the mark at the end.
fn kept_address(url: &str) -> Option<String> {
    let web = url.starts_with("http://") || url.starts_with("https://");
    let base = url.split('#').next().unwrap_or(url);
    web.then(|| format!("{base}#saganak-keep"))
}

/// "just now", "14:32", or "16 Dec 14:32" for an earlier day.
pub(super) fn when(at: i64, now: i64, names: &Names, texts: &Texts) -> String {
    if (0..60_000).contains(&(now - at)) {
        return texts.get("req_just_now", &[]);
    }
    let (Some(at), Some(now)) = (calendar::local(at), calendar::local(now)) else {
        return String::new();
    };
    let time = at.strftime("%H:%M");
    if at.date() == now.date() {
        time.to_string()
    } else {
        format!("{} {time}", names.day_month(at.date()))
    }
}

pub struct RowTexts<'a> {
    pub texts: &'a Texts,
    pub names: &'a Names,
    pub now: i64,
}

pub fn request_row(r: &IncomingRequest, links: &Links, unfolded: bool, listed: bool, t: &RowTexts<'_>) -> RequestRow {
    let shown = links.names.len().min(if unfolded { UNFOLDED } else { FOLDED });
    let total = usize::try_from(r.items).unwrap_or(usize::MAX);
    RequestRow {
        id: ui_id(r.id),
        title: r.title.as_str().into(),
        sender: r.sender.name.as_str().into(),
        when: when(r.received_at, t.now, t.names, t.texts).into(),
        hosts: r.hosts.as_str().into(),
        category: if r.kind == RequestKind::Page {
            0
        } else {
            list::category_index(files::category_of(&r.title, None))
        },
        cookies: r.cookies,
        choose: r.choose,
        listed,
        local: r.local(),
        torrent: r.kind == RequestKind::Torrent,
        browser: r.sender.kind == SenderKind::Extension
            && matches!(r.kind, RequestKind::Links | RequestKind::Torrent)
            && links.url.as_deref().and_then(kept_address).is_some(),
        links: if shown == 0 {
            ModelRc::default()
        } else {
            model(links.names[..shown].iter().map(SharedString::from).collect())
        },
        more: if links.names.is_empty() {
            0
        } else {
            i32::try_from(total.saturating_sub(shown)).unwrap_or(i32::MAX)
        },
        url: links.url.as_deref().map_or_default(saganak_service::mask).into(),
        files: if links.size.is_some() {
            i32::try_from(r.items).unwrap_or(i32::MAX)
        } else {
            0
        },
        offer: links
            .size
            .as_ref()
            .map_or_default(|size| t.texts.get("req_offer", &[&r.sender.name, &r.items, size]))
            .into(),
        size: links.size.as_deref().unwrap_or_default().into(),
        no_room: SharedString::new(),
        selected: false,
    }
}

pub fn answered_row(r: &IncomingRequest, t: &RowTexts<'_>) -> AnsweredRow {
    let at = r.answered_at.unwrap_or(r.received_at);
    AnsweredRow {
        id: ui_id(r.id),
        title: r.title.as_str().into(),
        sender: r.sender.name.as_str().into(),
        when: when(at, t.now, t.names, t.texts).into(),
        state: match r.state {
            RequestState::Rejected => 2,
            RequestState::Expired => 3,
            RequestState::Waiting | RequestState::Accepted => 1,
        },
        undo: undoable(r, t.now),
    }
}

fn undoable(r: &IncomingRequest, now: i64) -> bool {
    matches!(r.state, RequestState::Rejected | RequestState::Expired)
        && r.answered_at.is_some_and(|at| at + UNDO_MS > now)
}

/// The request to focus once the shown ones change: the same one, or the nearest that is left after it was answered.
fn next_focus(old: &[RequestId], new: &[RequestId], focused: Option<RequestId>) -> Option<RequestId> {
    let left = |id: &&RequestId| new.contains(id);
    focused
        .filter(|id| new.contains(id))
        .or_else(|| {
            let at = old.iter().position(|id| Some(*id) == focused)?;
            old[at..]
                .iter()
                .find(left)
                .or_else(|| old[..at].iter().rev().find(left))
                .copied()
        })
        .or_else(|| new.first().copied())
}

/// How many requests wait.
pub fn waiting_count() -> usize {
    PAGE.with_borrow(|p| p.order.len())
}

/// Whether something is open that a change of page would hide or break.
fn dialog_open(w: &crate::AppWindow) -> bool {
    w.get_modal_open()
        || w.global::<crate::ShareAskState>().get_open()
        || w.global::<crate::TorrentDialogState>().get_kind() != 0
        || w.global::<crate::TorrentTabsState>().get_dialog()
}

/// Keeps what is still there chosen; when nothing is left of it, the request the keys act on is.
fn keep_chosen(s: &mut Selection<RequestId>, old: &[RequestId], new: &[RequestId]) {
    let focus = next_focus(old, new, s.focus);
    s.selected.retain(|id| new.contains(id));
    s.anchor = s.anchor.filter(|id| new.contains(id));
    s.focus = focus;
    if let (true, Some(id)) = (s.selected.is_empty(), focus) {
        s.pick(new, id, Pick::Only);
    }
}

/// Takes over the mark and the links of the row shown now, as another model of the same links counts as a change.
fn like_kept(mut row: RequestRow, kept: Option<RequestRow>) -> RequestRow {
    if let Some(kept) = kept.filter(|k| k.id == row.id) {
        row.selected = kept.selected;
        if kept.links.iter().eq(row.links.iter()) {
            row.links = kept.links;
        }
    }
    row
}

impl Presenter {
    pub(super) fn requests_changed(&self) {
        let list = self.service.requests();
        let now = now_ms();
        let names = Names::new(&texts());
        let t = RowTexts {
            texts: &texts(),
            names: &names,
            now,
        };
        let (waiting, answered): (Vec<_>, Vec<_>) = list.iter().partition(|r| r.state == RequestState::Waiting);
        let order: Vec<RequestId> = waiting.iter().map(|r| r.id).collect();
        let (rows, old) = PAGE.with_borrow_mut(|page| {
            page.links.retain(|id, _| order.contains(id));
            page.no_room.retain(|id, _| order.contains(id));
            page.unfolded.retain(|id| order.contains(id));
            let state = self.state.borrow();
            let known: HashSet<&str> = state.items.iter().map(|d| d.url.as_str()).collect();
            let rows: Vec<RequestRow> = waiting
                .iter()
                .map(|r| {
                    if page.links.get(&r.id).is_none_or(|l| l.received_at != r.received_at) {
                        let payload = self.service.request_payload(r.id).unwrap_or_default();
                        page.links
                            .insert(r.id, Links::of(r.received_at, &payload, |b| self.bytes(b)));
                    }
                    let links = page.links.get(&r.id).cloned().unwrap_or_default();
                    let listed = links.url.as_deref().is_some_and(|u| known.contains(u));
                    let mut row = request_row(r, &links, page.unfolded.contains(&r.id), listed, &t);
                    if let Some(more) = page.no_room.get(&r.id) {
                        row.no_room = texts().get("req_no_room", &[&self.bytes(*more)]).into();
                    }
                    row
                })
                .collect();
            let old = std::mem::replace(&mut page.order, order.clone());
            keep_chosen(&mut page.selection, &old, &order);
            (rows, old)
        });
        let answered = answered.iter().map(|r| answered_row(r, &t)).collect();
        let Some(w) = self.window() else { return };
        let st = RequestsState::get(&w);
        let same = old == order;
        let kept = st.get_waiting();
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| like_kept(row, kept.row_data(i)))
            .collect();
        keep_rows(&kept, rows, |m| st.set_waiting(m));
        keep_rows(&st.get_answered(), answered, |m| st.set_answered(m));
        st.set_count(i32::try_from(order.len()).unwrap_or(i32::MAX));
        self.paint_chosen(&st);
        if !same && w.get_section() == 4 && !w.get_modal_open() {
            w.invoke_restore_focus();
        }
        self.paint_status_line();
        let leaves = order.is_empty() && !can_undo();
        if leaves && PAGE.with_borrow_mut(|p| std::mem::take(&mut p.go_back)) && w.get_section() == 4 {
            w.set_section(0);
            self.pass_notice_on();
        }
    }

    /// Says what became of an answer, with Undo for the requests in `undo`.
    fn note(&self, text: String, undo: Vec<RequestId>) {
        let shown = self.window().filter(|w| w.get_section() == 4);
        let Some(w) = shown else {
            self.tell_in_main(&text);
            return;
        };
        let st = RequestsState::get(&w);
        st.set_notice(text.as_str().into());
        st.set_notice_action(if undo.is_empty() {
            SharedString::new()
        } else {
            texts().get("snack_undo", &[]).into()
        });
        st.set_notice_shown(true);
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::SingleShot, WAIT, || later(|p| p.note_over()));
        NOTICE.with_borrow_mut(|n| {
            n.text = text;
            n.undo = undo;
            n.timer = Some(timer);
        });
    }

    fn take_notice(&self) -> Notice {
        if let Some(w) = self.window() {
            RequestsState::get(&w).set_notice_shown(false);
        }
        NOTICE.take()
    }

    fn note_over(&self) {
        self.take_notice();
        self.requests_changed();
    }

    pub(super) fn undo_notice(&self) {
        for id in self.take_notice().undo {
            self.service.restore_request(id);
        }
    }

    /// Tells in the main window what the page was still telling as it went.
    fn pass_notice_on(&self) {
        let notice = self.take_notice();
        if !notice.text.is_empty() && notice.undo.is_empty() {
            self.tell_in_main(&notice.text);
        }
    }

    /// Says it there unless a delete waits behind its Undo, which another message would carry out.
    fn tell_in_main(&self, text: &str) {
        let free = self.state.borrow().snack != SnackAction::Delete;
        if free && super::desktop::shown() {
            self.snack(text, SnackAction::None);
        }
    }

    /// Marks the chosen requests and tells the page about them.
    fn paint_chosen(&self, st: &RequestsState<'_>) {
        let (order, chosen) = PAGE.with_borrow(|p| (p.order.clone(), p.selection.clone()));
        let rows = st.get_waiting();
        let mut only = None;
        for (i, id) in order.iter().enumerate() {
            let Some(mut row) = rows.row_data(i) else { break };
            let before = std::mem::replace(&mut row.selected, chosen.selected.contains(id));
            if row.selected && chosen.selected.len() == 1 {
                only = Some(row.clone());
            }
            if row.selected != before {
                rows.set_row_data(i, row);
            }
        }
        let only = only.unwrap_or_default();
        if only.files > 0 {
            self.read_place();
        }
        st.set_shown(only);
        st.set_selected_count(i32::try_from(chosen.selected.len()).unwrap_or(i32::MAX));
        st.set_focused(chosen.focus.map_or(-1, ui_id));
        let at = chosen.focus.and_then(|f| order.iter().position(|id| *id == f));
        st.set_focused_row(at.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1));
    }

    /// Shows where offered files go and how much room there is.
    fn read_place(&self) {
        let fresh = PAGE.with_borrow_mut(|p| {
            let fresh = p.place_read.is_some_and(|at| at.elapsed() < PLACE_KEPT);
            if !fresh {
                p.place_read = Some(Instant::now());
            }
            fresh
        });
        if fresh {
            return;
        }
        let dir = {
            let s = self.settings.borrow();
            match (s.storage_kind, &s.storage_dir) {
                (StorageKind::Path, Some(dir)) => PathBuf::from(dir),
                _ => self.adding.default_dir().to_owned(),
            }
        };
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let free = service.free_space(&dir);
            later(move |p| {
                if let Some(w) = p.window() {
                    let st = RequestsState::get(&w);
                    st.set_place(dir.display().to_string().into());
                    st.set_free(free.map_or_default(|b| p.bytes(b)).into());
                }
            });
        });
    }

    fn choose_requests(&self, change: impl FnOnce(&mut Selection<RequestId>, &[RequestId])) {
        PAGE.with_borrow_mut(|p| change(&mut p.selection, &p.order));
        if let Some(w) = self.window() {
            self.paint_chosen(&RequestsState::get(&w));
        }
    }

    pub(super) fn request_clicked(&self, id: RequestId, ctrl: bool, shift: bool) {
        self.choose_requests(|s, order| {
            s.pick(order, id, Pick::of(ctrl, shift));
        });
    }

    /// Does what a button or a menu entry says with the chosen requests.
    pub(super) fn request_act(&self, what: &str) {
        let ids: Vec<RequestId> = PAGE.with_borrow(|p| {
            let chosen = &p.selection.selected;
            p.order.iter().filter(|id| chosen.contains(id)).copied().collect()
        });
        match (what, ids.as_slice()) {
            (_, []) => {}
            ("accept", [id]) => self.accept_request(*id),
            ("accept", _) => self.accept_listed(ids, ""),
            ("options", [id]) => self.request_options(*id),
            ("browser", [id]) => self.reject_to_browser(*id),
            ("options" | "browser", _) => {}
            ("reject", _) => self.reject(ids),
            (how, _) => self.accept_listed(ids, how),
        }
    }

    /// Keeps the times and the Undo buttons right while the page is shown.
    pub(super) fn requests_tick(&self) {
        if self.window().is_some_and(|w| w.get_section() == 4) {
            self.requests_changed();
        } else {
            PAGE.with_borrow_mut(|p| p.go_back = false);
        }
    }

    /// Shows the page unless something is open over the window; false when it is.
    pub(super) fn open_requests(&self, focus: Option<RequestId>) -> bool {
        self.requests_changed();
        let Some(w) = self.window().filter(|w| !dialog_open(w)) else {
            return false;
        };
        w.set_section(4);
        if let Some(id) = focus.filter(|id| PAGE.with_borrow(|p| p.order.contains(id))) {
            RequestsState::get(&w).set_history(false);
            self.choose_requests(|s, order| s.pick(order, id, Pick::Only));
        }
        true
    }

    /// Shows what the browser extension sent, unless that would get in the way.
    pub fn request_arrived(&self, ids: &[RequestId]) {
        let Some(w) = self.window() else { return };
        let active = crate::os::is_active(w.window());
        if !active {
            if crate::os::busy_full_screen() || self.settings_asking() {
                if let Some(r) = ids.last().and_then(|id| self.service.request(*id)) {
                    crate::notifier::tell_request(&texts(), &r, waiting_count());
                }
                return;
            }
            self.show_window();
        }
        let looking = w.get_section() == 4;
        let focused = id_of(RequestsState::get(&w).get_focused());
        let at_another = PAGE.with_borrow(|p| p.order.contains(&focused)) && !ids.contains(&focused);
        if active && looking && at_another {
            return;
        }
        if self.open_requests(ids.last().copied()) {
            PAGE.with_borrow_mut(|p| {
                p.guard = Some(Instant::now());
                p.go_back |= !looking;
            });
        }
    }

    pub(super) fn waiting_requests(&self) -> Vec<RequestId> {
        self.service
            .requests()
            .iter()
            .filter(|r| r.state == RequestState::Waiting)
            .map(|r| r.id)
            .collect()
    }

    pub(super) fn unfold_request(&self, id: RequestId) {
        PAGE.with_borrow_mut(|p| {
            if !p.unfolded.remove(&id) {
                p.unfolded.insert(id);
            }
        });
        self.requests_changed();
    }

    pub(super) fn request_key(&self, key: &str) {
        let answers = matches!(key, "accept" | "options" | "accept-all" | "reject");
        let held = PAGE.with_borrow_mut(|p| {
            let now = Instant::now();
            let held = guarded(p.guard, now);
            if held && !answers {
                p.guard = Some(now);
            }
            held
        });
        if key == "other" || (held && answers) {
            return;
        }
        let (key, extend) = key.strip_suffix("-extend").map_or((key, false), |k| (k, true));
        let to = match key {
            "up" => Move::Up,
            "down" => Move::Down,
            "home" => Move::Home,
            "end" => Move::End,
            "all" => return self.choose_requests(Selection::all),
            "accept-all" => {
                let order = PAGE.with_borrow(|p| p.order.clone());
                return self.accept_listed(order, "");
            }
            "undo" => return self.undo_request(),
            _ => return self.request_act(key),
        };
        self.choose_requests(|s, order| {
            s.step(order, to, extend, false);
        });
    }

    pub(super) fn accept_request(&self, id: RequestId) {
        if self.service.request(id).is_some_and(|r| r.choose) {
            self.request_options(id);
        } else {
            self.accept_listed(vec![id], "");
        }
    }

    /// Accepts the requests the way the menu entry `how` says, or with the usual settings.
    pub(super) fn accept_listed(&self, ids: Vec<RequestId>, how: &str) {
        let mut accept = AcceptHow::default();
        if how == "paused" {
            accept.paused = true;
        } else if how == "folder" {
            let Some(w) = self.window() else { return };
            let dialog = rfd::AsyncFileDialog::new().set_directory(self.adding.default_dir());
            pick(w.window(), dialog, Ask::Folder, move |p, dir| {
                accept.folder = Some((StorageKind::Path, Some(dir.display().to_string())));
                p.accept_as(ids, accept);
            });
            return;
        } else if let Some(i) = how.strip_prefix("queue:").and_then(|i| i.parse().ok()) {
            let names: Vec<String> = self.settings.borrow().queues.iter().map(|q| q.name.clone()).collect();
            accept.queue = match list::queue_at(i, &names) {
                Some(list::Queue::Named(name)) => AcceptQueue::Named(name),
                Some(list::Queue::Main) => AcceptQueue::Main,
                None => return,
            };
        }
        self.accept_as(ids, accept);
    }

    fn accept_as(&self, ids: Vec<RequestId>, accept: AcceptHow) {
        let service = self.service.clone();
        self.rt.spawn_blocking(move || {
            let one = ids.len() == 1;
            let done = service.accept_requests(&ids, &accept);
            later(move |p| p.accepted(&done, one));
        });
    }

    fn accepted(&self, done: &Accepted, one: bool) {
        if !done.no_room.is_empty() {
            PAGE.with_borrow_mut(|p| p.no_room.extend(done.no_room.iter().copied()));
            self.requests_changed();
        }
        if let (true, [id]) = (one, done.choose.as_slice()) {
            self.request_options(*id);
        } else if !done.choose.is_empty() {
            let text = texts().get("req_accepted_choose", &[&done.accepted, &done.choose.len()]);
            self.note(text, Vec::new());
        } else if let Some((_, more)) = done.no_room.first() {
            self.note(texts().get("req_no_room", &[&self.bytes(*more)]), Vec::new());
        } else if done.accepted > 0 {
            self.note(texts().get("req_accepted", &[&done.accepted]), Vec::new());
        }
    }

    /// Opens the add window with what the request carries; it is accepted once that is added.
    pub(super) fn request_options(&self, id: RequestId) {
        if self.service.request(id).is_some_and(|r| r.kind == RequestKind::Files) {
            self.open_offer_options(id);
            return;
        }
        let Some(payload) = self.service.open_request(id) else {
            return;
        };
        let mut request: Request = payload.add.request().unwrap_or_default().into();
        request.page = payload.page;
        request.focus_clip = payload.clip;
        request.incoming = Some(id);
        self.adding.open(request, self.decimal());
    }

    /// Asks where the offered files go and when they start.
    fn open_offer_options(&self, id: RequestId) {
        let Some(w) = self.window() else { return };
        PAGE.with_borrow_mut(|p| p.options = Some((id, None)));
        let settings = self.settings.borrow().clone();
        let names = settings.queues.iter().map(|q| q.name.clone());
        let main = texts().get("queue_main", &[]);
        let queues: Vec<String> = std::iter::once(main).chain(names).collect();
        let default = settings.default_queue.and_then(|name| {
            let at = settings.queues.iter().position(|q| q.name == name)?;
            i32::try_from(at + 1).ok()
        });
        let st = RequestsState::get(&w);
        st.set_options_queues(model(queues.into_iter().map(SharedString::from).collect()));
        st.set_options_queue(default.unwrap_or(0));
        st.set_options_paused(false);
        st.set_options_folder(SharedString::new());
        st.set_options_open(true);
    }

    pub(super) fn pick_offer_folder(&self) {
        let Some(w) = self.window() else { return };
        let dialog = rfd::AsyncFileDialog::new().set_directory(self.adding.default_dir());
        pick(w.window(), dialog, Ask::Folder, |p, dir| {
            if let Some(w) = p.window() {
                RequestsState::get(&w).set_options_folder(dir.display().to_string().into());
            }
            PAGE.with_borrow_mut(|page| {
                if let Some((_, folder)) = &mut page.options {
                    *folder = Some(dir);
                }
            });
        });
    }

    pub(super) fn accept_offer(&self) {
        let options = PAGE.with_borrow_mut(|p| p.options.take());
        let (Some((id, folder)), Some(w)) = (options, self.window()) else {
            return;
        };
        let st = RequestsState::get(&w);
        st.set_options_open(false);
        let names: Vec<String> = self.settings.borrow().queues.iter().map(|q| q.name.clone()).collect();
        let accept = AcceptHow {
            paused: st.get_options_paused(),
            queue: match list::queue_at(st.get_options_queue(), &names) {
                Some(list::Queue::Named(name)) => AcceptQueue::Named(name),
                _ => AcceptQueue::Main,
            },
            folder: folder.map(|dir| (StorageKind::Path, Some(dir.display().to_string()))),
        };
        self.accept_as(vec![id], accept);
    }

    pub(super) fn reject(&self, ids: Vec<RequestId>) {
        let rejected = self.service.reject_requests(&ids);
        if rejected > 0 {
            self.note(texts().get("req_rejected", &[&rejected]), ids);
        }
    }

    /// Rejects the request and lets the browser download it itself.
    pub(super) fn reject_to_browser(&self, id: RequestId) {
        let payload = self.service.request_payload(id);
        let address = payload
            .as_ref()
            .and_then(|p| p.add.items.first())
            .and_then(|i| kept_address(&i.url));
        if let Some(address) = address
            && self.service.reject_requests(&[id]) == 1
        {
            crate::platform::open_url(&address);
        }
    }

    /// Brings back what the page offers, or the last request rejected a short while ago.
    fn undo_request(&self) {
        if can_undo() {
            self.undo_notice();
            return;
        }
        let now = now_ms();
        let last = self
            .service
            .requests()
            .into_iter()
            .filter(|r| r.state == RequestState::Rejected && undoable(r, now))
            .max_by_key(|r| r.answered_at);
        if let Some(r) = last {
            self.service.restore_request(r.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use saganak_domain::requests::Sender;

    use super::*;

    fn request(id: i64, title: &str, hosts: &str, items: u32) -> IncomingRequest {
        IncomingRequest {
            id: RequestId(id),
            sender: Sender {
                kind: SenderKind::Extension,
                key: "ext:firefox".into(),
                name: "Firefox".into(),
            },
            uid: None,
            received_at: 1_000_000,
            answered_at: None,
            state: RequestState::Waiting,
            kind: RequestKind::Links,
            title: title.into(),
            hosts: hosts.into(),
            items,
            cookies: false,
            choose: false,
        }
    }

    fn row(r: &IncomingRequest, links: &Links, unfolded: bool) -> RequestRow {
        let texts = Texts::new("en");
        let names = Names::new(&texts);
        let t = RowTexts {
            texts: &texts,
            names: &names,
            now: 1_030_000,
        };
        request_row(r, links, unfolded, false, &t)
    }

    #[test]
    fn a_long_list_names_its_first_links_until_it_is_unfolded() {
        let links = Links {
            names: (0..200).map(|n| format!("{n}.jpg")).collect(),
            ..Links::default()
        };
        let r = request(1, "Photos", "example.com", 250);
        let folded = row(&r, &links, false);
        assert_eq!((folded.links.row_count(), folded.more), (3, 247));
        assert_eq!(folded.links.row_data(2).as_deref(), Some("2.jpg"));
        let unfolded = row(&r, &links, true);
        assert_eq!((unfolded.links.row_count(), unfolded.more), (200, 50));
    }

    #[test]
    fn a_single_link_shows_its_name_and_where_it_leads() {
        let long = format!("{}.zip", "x".repeat(150));
        let r = row(&request(7, &long, "192.168.1.1", 1), &Links::default(), false);
        assert_eq!(
            (r.id, r.title.as_str(), r.when.as_str()),
            (7, long.as_str(), "just now")
        );
        assert_eq!((r.links.row_count(), r.more), (0, 0));
        assert!(r.local);
        assert_eq!(r.category, list::category_index(files::category_of("a.zip", None)));
        assert!(!row(&request(8, "a.zip", "example.com", 1), &Links::default(), false).local);
    }

    #[test]
    fn the_browser_can_download_only_a_single_link_of_its_own() {
        let links = |url: &str| Links {
            url: Some(url.into()),
            ..Links::default()
        };
        let mut r = request(1, "a.zip", "example.com", 1);
        assert!(row(&r, &links("https://example.com/a.zip"), false).browser);
        assert!(!row(&r, &links("magnet:?xt=urn:btih:abc"), false).browser);
        assert!(!row(&r, &Links::default(), false).browser);
        r.sender.kind = SenderKind::Lan;
        assert!(!row(&r, &links("https://example.com/a.zip"), false).browser);
        assert_eq!(
            kept_address("https://example.com/a.zip#part").as_deref(),
            Some("https://example.com/a.zip#saganak-keep")
        );
    }

    #[test]
    fn only_a_recent_rejection_can_be_undone() {
        let mut r = request(1, "a.zip", "example.com", 1);
        r.answered_at = Some(1_000_000);
        r.state = RequestState::Accepted;
        assert!(!undoable(&r, 1_000_001));
        r.state = RequestState::Rejected;
        assert!(undoable(&r, 1_000_001));
        assert!(!undoable(&r, 1_000_000 + UNDO_MS));
    }

    #[test]
    fn enter_waits_a_moment_after_the_page_opened_by_itself() {
        let now = Instant::now();
        assert!(!guarded(None, now));
        assert!(guarded(Some(now), now));
        assert!(guarded(Some(now), now + GUARD.saturating_sub(Duration::from_millis(1))));
        assert!(!guarded(Some(now), now + GUARD));
    }

    #[test]
    fn answered_requests_leave_the_choice_and_the_nearest_takes_it() {
        let ids = |v: &[i64]| v.iter().copied().map(RequestId).collect::<Vec<_>>();
        let (old, mut s) = (ids(&[4, 3, 2, 1]), Selection::default());
        s.pick(&old, RequestId(3), Pick::Only);
        s.pick(&old, RequestId(2), Pick::Range);
        keep_chosen(&mut s, &old, &ids(&[5, 4, 2, 1]));
        assert_eq!(s.selected, ids(&[2]).into_iter().collect());
        keep_chosen(&mut s, &ids(&[5, 4, 2, 1]), &ids(&[5, 4, 1]));
        assert_eq!(
            (s.selected, s.focus),
            (ids(&[1]).into_iter().collect(), Some(RequestId(1)))
        );
    }

    #[test]
    fn the_focus_stays_or_moves_to_the_nearest_request() {
        let ids = |v: &[i64]| v.iter().copied().map(RequestId).collect::<Vec<_>>();
        let focus = |old: &[i64], new: &[i64], at: i64| next_focus(&ids(old), &ids(new), Some(RequestId(at)));
        assert_eq!(focus(&[3, 2, 1], &[4, 3, 2, 1], 2), Some(RequestId(2)));
        assert_eq!(focus(&[3, 2, 1], &[3, 1], 2), Some(RequestId(1)));
        assert_eq!(focus(&[3, 2, 1], &[3, 2], 1), Some(RequestId(2)));
        assert_eq!(focus(&[], &[5, 4], -1), Some(RequestId(5)));
        assert_eq!(focus(&[5], &[], 5), None);
    }

    #[test]
    fn an_unchanged_request_keeps_its_row() {
        let links = Links {
            names: vec!["a.jpg".into(), "b.jpg".into()],
            ..Links::default()
        };
        let r = request(1, "Photos", "example.com", 2);
        let mut kept = row(&r, &links, false);
        kept.selected = true;
        assert_ne!(row(&r, &links, false), kept);
        assert_eq!(like_kept(row(&r, &links, false), Some(kept.clone())), kept);
        let other = request(2, "Photos", "example.com", 2);
        assert!(!like_kept(row(&other, &links, false), Some(kept)).selected);
    }
}
