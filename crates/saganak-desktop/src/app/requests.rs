//! The incoming requests window: shows what waits and what was answered, and carries out the answers.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use saganak_domain::download::StorageKind;
use saganak_domain::files;
use saganak_domain::requests::{IncomingRequest, RequestId, RequestKind, RequestState, SenderKind};
use saganak_i18n::{Texts, texts};
use saganak_service::requests::UNDO_MS;
use saganak_service::{AcceptHow, AcceptQueue, Accepted, OfferedFile, RequestPayload};
use slint::{ComponentHandle, Global, Model, ModelRc, SharedString, VecModel};

use super::desktop::when_ready;
use super::own_window::{self, Follows, Made, Stay, follow, let_go, own, stay, take_away};
use super::pick::{Ask, pick};
use super::undo::{SnackAction, WAIT};
use super::{Presenter, keep_rows, later};
use crate::adding::{Request, now_ms};
use crate::calendar::{self, Names};
use crate::order::{Order, compare};
use crate::os::is_active;
use crate::selection::{Move, Pick, Selection};
use crate::{
    AnsweredRow, ImportWindow, LogsWindow, RequestRow, RequestsState, RequestsWindow, SettingsWindow, StatsWindow, list,
};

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
    /// How the table's titles sort them; until one is clicked the newest is first.
    sort: Option<Order>,
    /// Which of them are chosen.
    selection: Selection<RequestId>,
    /// When the window opened by itself, or another key was pressed soon after that.
    guard: Option<Instant>,
    /// The window opened by itself, so the last answer closes it.
    by_itself: bool,
    /// What was in front when it did.
    came_from: Option<isize>,
    /// How many bytes more the files of a request need than there is room for.
    no_room: BTreeMap<RequestId, u64>,
    /// When the free space was read.
    place_read: Option<Instant>,
    /// The offer whose options are open, and the folder chosen for it.
    options: Option<(RequestId, Option<PathBuf>)>,
}

const ARRIVED: i32 = 4;
const NEWEST_FIRST: Order = Order {
    column: ARRIVED,
    descending: true,
};

/// Sorts the waiting requests by a column of their table; those without a source come last when it is by that.
fn sort_waiting(rows: &mut [&IncomingRequest], order: Order) {
    let down = order.descending;
    let text = |s: &str| (!s.is_empty()).then(|| s.to_lowercase());
    rows.sort_by(|a, b| match order.column {
        0 => compare(text(&a.title), text(&b.title), down),
        1 => compare(text(&a.sender.name), text(&b.sender.name), down),
        2 => compare(text(&a.hosts), text(&b.hosts), down),
        _ => compare(Some(a.received_at), Some(b.received_at), down),
    });
}

/// Where the window is when a request comes from the browser.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Closed,
    Away,
    Behind,
    Front,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrival {
    /// Only the notification and the number tell of it.
    Tell,
    /// The person is at another request, which stays chosen.
    Stay,
    Show {
        by_itself: bool,
    },
}

fn arrival(place: Place, busy: bool, at_another: bool) -> Arrival {
    match place {
        _ if busy => Arrival::Tell,
        Place::Front if at_another => Arrival::Stay,
        _ => Arrival::Show {
            by_itself: place == Place::Closed,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    No,
    Close,
    Tray,
}

/// What becomes of the window once nothing waits in it; `held` while something in it still needs it.
fn leave(stay: Stay, by_itself: bool, held: bool) -> Leave {
    match stay {
        _ if held => Leave::No,
        Stay::Visiting => Leave::Tray,
        _ if by_itself => Leave::Close,
        _ => Leave::No,
    }
}

/// What the window tells about the last answer.
#[derive(Default)]
struct Notice {
    text: String,
    /// The rejected requests that Undo brings back.
    undo: Vec<RequestId>,
    timer: Option<slint::Timer>,
}

fn take_notice() -> Notice {
    if let Some(w) = own::<RequestsWindow>() {
        RequestsState::get(&w).set_notice_shown(false);
    }
    NOTICE.take()
}

fn can_undo() -> bool {
    NOTICE.with_borrow(|n| !n.undo.is_empty())
}

/// How long the free space that was read is good for.
const PLACE_KEPT: Duration = Duration::from_secs(10);

/// How long Enter, Delete and Escape do nothing after the window opened by itself, as they may have been meant for what
/// the person was typing.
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

impl Made for RequestsWindow {
    fn make(p: &Rc<Presenter>) -> Option<Self> {
        let w = Self::new().ok()?;
        p.connect_requests_window(&w);
        Some(w)
    }
}

impl Follows for RequestsWindow {
    fn renew(&self, p: &Presenter) {
        p.devices_changed();
        p.requests_changed();
    }

    fn leave_questions(&self) {
        self.invoke_leave_questions();
    }
}

impl Presenter {
    pub(super) fn open_requests(self: &Rc<Self>) {
        PAGE.with_borrow_mut(|p| p.by_itself = false);
        self.show_own::<RequestsWindow>(true);
        // Devices that were off while this one asked may have answered meanwhile.
        self.service.refresh_sent();
    }

    pub(super) fn dress_requests_window(&self, w: &RequestsWindow) {
        w.invoke_paint_widgets(self.dress_window(&w.global(), &w.global()));
        w.set_queues(self.queue_entries());
    }

    fn connect_requests_window(self: &Rc<Self>, w: &RequestsWindow) {
        crate::menu_keys::install(&w.global());
        super::widths::install(&w.global());
        follow(w);
        Self::connect_requests(&w.global(), &self.on());
        w.on_window_key(|action| super::with_presenter(|p| p.window_key(&action)));
        w.on_boxed_changed(|| later(|p| p.leave_answered()));
        w.on_cancelled(|| super::with_presenter(|p| p.cancel_requests()));
        w.window().on_close_requested(|| {
            later(|p| p.close_requests());
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    /// Escape and Ctrl+W, which may have been meant for what the person was typing.
    fn cancel_requests(&self) {
        if !PAGE.with_borrow(|p| guarded(p.guard, Instant::now())) {
            self.close_requests();
        }
    }

    fn close_requests(&self) {
        let Some(w) = own::<RequestsWindow>() else { return };
        take_notice();
        self.leave_requests();
        let_go(w);
        PAGE.with_borrow_mut(|p| {
            p.links.clear();
            p.options = None;
            p.place_read = None;
            p.by_itself = false;
            p.came_from = None;
        });
    }

    /// Lets the window go once the last answer is given, when nobody but a request opened it.
    pub(super) fn leave_answered(&self) {
        let Some(w) = own::<RequestsWindow>() else { return };
        let (empty, by_itself) = PAGE.with_borrow(|p| (p.order.is_empty(), p.by_itself));
        let held = !empty || can_undo() || w.get_boxed() || super::pick::is_over(w.window());
        let leave = leave(stay::<RequestsWindow>(), by_itself, held);
        if leave == Leave::No {
            return;
        }
        let notice = take_notice();
        let before = PAGE.with_borrow_mut(|p| p.came_from.take());
        if let Some(before) = before.filter(|_| is_active(w.window())) {
            crate::os::give_front(before);
        }
        if leave == Leave::Close {
            self.close_requests();
        } else {
            self.leave_requests();
            take_away::<RequestsWindow>();
        }
        if !notice.text.is_empty() {
            self.tell_in_main(&notice.text);
        }
    }

    pub(super) fn requests_changed(&self) {
        let list = self.service.requests();
        let (mut waiting, answered): (Vec<_>, Vec<_>) = list.iter().partition(|r| r.state == RequestState::Waiting);
        sort_waiting(&mut waiting, PAGE.with_borrow(|p| p.sort.unwrap_or(NEWEST_FIRST)));
        let order: Vec<RequestId> = waiting.iter().map(|r| r.id).collect();
        let count = i32::try_from(order.len()).unwrap_or(i32::MAX);
        let same = PAGE.with_borrow_mut(|page| {
            page.links.retain(|id, _| order.contains(id));
            page.no_room.retain(|id, _| order.contains(id));
            page.unfolded.retain(|id| order.contains(id));
            let old = std::mem::replace(&mut page.order, order.clone());
            keep_chosen(&mut page.selection, &old, &order);
            old == order
        });
        if let Some(main) = self.window() {
            RequestsState::get(&main).set_count(count);
        }
        let seen = !own_window::unseen::<RequestsWindow>();
        if let Some(w) = own::<RequestsWindow>().filter(|_| seen) {
            self.paint_requests(&RequestsState::get(&w), &waiting, &answered);
            if !same && !w.get_boxed() {
                w.invoke_restore_focus();
            }
        }
        self.leave_answered();
    }

    fn paint_requests(&self, st: &RequestsState<'_>, waiting: &[&IncomingRequest], answered: &[&IncomingRequest]) {
        let names = Names::new(&texts());
        let t = RowTexts {
            texts: &texts(),
            names: &names,
            now: now_ms(),
        };
        let rows: Vec<RequestRow> = PAGE.with_borrow_mut(|page| {
            let state = self.state.borrow();
            let known: HashSet<&str> = state.items.iter().map(|d| d.url.as_str()).collect();
            waiting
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
                .collect()
        });
        let answered = answered.iter().map(|r| answered_row(r, &t)).collect();
        let kept = st.get_waiting();
        let rows: Vec<RequestRow> = rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| like_kept(row, kept.row_data(i)))
            .collect();
        st.set_count(i32::try_from(rows.len()).unwrap_or(i32::MAX));
        let sort = PAGE.with_borrow(|p| p.sort.unwrap_or(NEWEST_FIRST));
        st.set_sort(sort.column);
        st.set_sort_descending(sort.descending);
        keep_rows(&kept, rows, |m| st.set_waiting(m));
        keep_rows(&st.get_answered(), answered, |m| st.set_answered(m));
        self.paint_chosen(st);
    }

    /// A click on a title of the table: the same one turns the order around.
    pub(super) fn sort_requests(&self, column: i32) {
        PAGE.with_borrow_mut(|p| {
            let sort = p.sort.unwrap_or(NEWEST_FIRST);
            p.sort = Some(sort.flipped(column, column == ARRIVED));
        });
        self.requests_changed();
    }

    /// Says what became of an answer, with Undo for the requests in `undo`.
    fn note(&self, text: String, undo: Vec<RequestId>) {
        let shown = own::<RequestsWindow>().filter(|w| w.window().is_visible());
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

    fn note_over(&self) {
        take_notice();
        self.leave_answered();
    }

    pub(super) fn undo_notice(&self) {
        for id in take_notice().undo {
            self.service.restore_request(id);
        }
    }

    /// Says it in the main window, unless a delete waits behind its Undo, which another message would carry out.
    fn tell_in_main(&self, text: &str) {
        let free = self.state.borrow().snack != SnackAction::Delete;
        if free && super::desktop::shown() {
            self.snack(text, SnackAction::None);
        }
    }

    /// Marks the chosen requests and tells the window about them.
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
                if let Some(w) = own::<RequestsWindow>() {
                    let st = RequestsState::get(&w);
                    st.set_place(dir.display().to_string().into());
                    st.set_free(free.map_or_default(|b| p.bytes(b)).into());
                }
            });
        });
    }

    fn choose_requests(&self, change: impl FnOnce(&mut Selection<RequestId>, &[RequestId])) {
        PAGE.with_borrow_mut(|p| change(&mut p.selection, &p.order));
        if let Some(w) = own::<RequestsWindow>() {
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

    /// Keeps the times and the Undo buttons right while the window is seen.
    pub(super) fn requests_tick(&self) {
        if !own_window::unseen::<RequestsWindow>() {
            self.requests_changed();
        }
    }

    /// Whether the person is at a question or a form, which a request must not cover.
    fn asking(&self) -> bool {
        own::<RequestsWindow>().is_some_and(|w| w.get_boxed() || super::pick::is_over(w.window()))
            || self.window().is_some_and(|w| is_active(w.window()) && dialog_open(&w))
            || own::<SettingsWindow>().is_some_and(|w| is_active(w.window()) && w.get_boxed())
            || own::<StatsWindow>().is_some_and(|w| is_active(w.window()) && w.get_boxed())
            || own::<LogsWindow>().is_some_and(|w| is_active(w.window()) && w.get_boxed())
            || own::<ImportWindow>().is_some_and(|w| is_active(w.window()) && w.get_boxed())
            || self.adding.window().is_some_and(|w| is_active(w.window()))
    }

    /// Shows what the browser extension sent, unless that would get in the way.
    pub fn request_arrived(self: &Rc<Self>, ids: &[RequestId]) {
        self.requests_changed();
        let place = match own::<RequestsWindow>() {
            None => Place::Closed,
            Some(w) if !w.window().is_visible() => Place::Away,
            Some(w) if is_active(w.window()) => Place::Front,
            Some(_) => Place::Behind,
        };
        let busy = self.asking() || (place != Place::Front && crate::os::busy_full_screen());
        let at_another = PAGE.with_borrow(|p| {
            p.selection
                .focus
                .is_some_and(|id| p.order.contains(&id) && !ids.contains(&id))
        });
        let by_itself = match arrival(place, busy, at_another) {
            Arrival::Show { by_itself } => by_itself,
            Arrival::Stay => return,
            Arrival::Tell => {
                if let Some(r) = ids.last().and_then(|id| self.service.request(*id)) {
                    crate::notifier::tell_request(&texts(), &r, waiting_count());
                }
                return;
            }
        };
        let front = crate::os::front().filter(|_| place != Place::Front);
        let Some(w) = self.show_own::<RequestsWindow>(false) else {
            return;
        };
        RequestsState::get(&w).set_history(false);
        PAGE.with_borrow_mut(|p| {
            p.by_itself |= by_itself;
            p.came_from = front.or(p.came_from);
            p.guard = Some(Instant::now());
        });
        if let Some(id) = ids.last().copied() {
            self.choose_requests(|s, order| {
                if order.contains(&id) {
                    s.pick(order, id, Pick::Only);
                }
            });
        }
        w.invoke_restore_focus();
        when_ready(&w, |_, _| PAGE.with_borrow_mut(|p| p.guard = Some(Instant::now())));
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
            let Some(w) = own::<RequestsWindow>() else { return };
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
        super::add_window::set_over_requests(true);
        self.adding.open(request, self.decimal());
    }

    /// Asks where the offered files go and when they start.
    fn open_offer_options(&self, id: RequestId) {
        let Some(w) = own::<RequestsWindow>() else { return };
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
        let Some(w) = own::<RequestsWindow>() else { return };
        let dialog = rfd::AsyncFileDialog::new().set_directory(self.adding.default_dir());
        pick(w.window(), dialog, Ask::Folder, |_, dir| {
            if let Some(w) = own::<RequestsWindow>() {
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
        let (Some((id, folder)), Some(w)) = (options, own::<RequestsWindow>()) else {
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

    /// Brings back what the window offers, or the last request rejected a short while ago.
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
    fn the_titles_sort_the_waiting_requests() {
        let list = [
            IncomingRequest {
                received_at: 3,
                ..request(1, "beta.zip", "", 1)
            },
            IncomingRequest {
                received_at: 1,
                ..request(2, "Alpha.zip", "b.example.com", 1)
            },
            IncomingRequest {
                received_at: 2,
                ..request(3, "gamma.zip", "a.example.com", 1)
            },
        ];
        let sorted = |column, descending| {
            let mut rows: Vec<&IncomingRequest> = list.iter().collect();
            sort_waiting(&mut rows, Order { column, descending });
            rows.iter().map(|r| r.id.0).collect::<Vec<_>>()
        };
        assert_eq!(sorted(0, false), [2, 1, 3], "capitals don't matter");
        assert_eq!(sorted(0, true), [3, 1, 2]);
        assert_eq!(sorted(1, true), [1, 2, 3], "the same sender keeps the order");
        assert_eq!(sorted(2, false), [3, 2, 1], "no source comes last");
        assert_eq!(sorted(2, true), [2, 3, 1]);
        assert_eq!(sorted(ARRIVED, true), [1, 3, 2]);
        assert_eq!(sorted(ARRIVED, false), [2, 3, 1]);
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
    fn a_request_shows_the_window_unless_it_is_in_the_way() {
        let places = [Place::Closed, Place::Away, Place::Behind, Place::Front];
        for place in places {
            assert_eq!(arrival(place, true, false), Arrival::Tell);
            assert_eq!(arrival(place, true, true), Arrival::Tell);
        }
        let shown = places.map(|place| arrival(place, false, false));
        let open = Arrival::Show { by_itself: false };
        assert_eq!(shown, [Arrival::Show { by_itself: true }, open, open, open]);
        assert_eq!(arrival(Place::Front, false, true), Arrival::Stay);
        assert_eq!(
            arrival(Place::Behind, false, true),
            open,
            "nobody is at the other request"
        );
    }

    #[test]
    fn only_a_window_that_nobody_opened_leaves() {
        for by_itself in [false, true] {
            assert_eq!(leave(Stay::Open, by_itself, true), Leave::No);
            assert_eq!(leave(Stay::Visiting, by_itself, true), Leave::No);
            assert_eq!(leave(Stay::Visiting, by_itself, false), Leave::Tray);
        }
        assert_eq!(leave(Stay::Open, false, false), Leave::No);
        assert_eq!(leave(Stay::Open, true, false), Leave::Close);
        let away = Stay::Away { small: false };
        assert_eq!(
            leave(away, false, false),
            Leave::No,
            "it comes back with the main window"
        );
        assert_eq!(leave(away, true, false), Leave::Close);
    }

    #[test]
    fn enter_waits_a_moment_after_the_window_opened_by_itself() {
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
