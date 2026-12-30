//! The window's life beside the tray: showing and hiding, requests from later copies, taskbar progress and the
//! clipboard banner.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use saganak_domain::download::{Download, Status};
use saganak_domain::queues::WhenDone;
use saganak_domain::settings::Settings;
use saganak_i18n::texts;
use slint::ComponentHandle;
use slint::platform::WindowEvent;
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::window::Window;

#[cfg(feature = "torrent")]
use super::pick::{Ask, pick_all};
use super::{Presenter, window_places};
use crate::add_window::Rect;
use crate::adding::Request;
use crate::os::clipboard_seq;
use crate::os::taskbar::{Progress, Taskbar};
use crate::os::tray::{self, TrayEvent};
use crate::tray_menu::Command;
use crate::window_state::{self, Placement};
use saganak_ipc::Message;

#[derive(Default)]
struct Desktop {
    taskbar: Option<Taskbar>,
    mini: Option<crate::MiniWindow>,
    mini_place: Option<Placement>,
    clipboard_seq: u32,
    /// The link last offered or dismissed, so it isn't offered again.
    offered: Option<String>,
    clipboard_timer: Option<slint::Timer>,
    drop_target: bool,
}

thread_local! {
    static DESKTOP: RefCell<Desktop> = RefCell::default();
    static VISIBLE: Cell<bool> = const { Cell::new(false) };
    /// Something wasn't painted while nobody could see the window.
    static MISSED: Cell<bool> = const { Cell::new(false) };
    static ENDING: (slint::Timer, Cell<Option<(WhenDone, i32)>>) = (slint::Timer::default(), Cell::new(None));
    static AWAKE: Cell<bool> = const { Cell::new(false) };
}

const ENDING_SECONDS: i32 = 30;

/// Takes what keeps the mini window's place; it may open together with the presenter.
pub fn use_mini_placement(placement: Placement) {
    DESKTOP.with_borrow_mut(|d| d.mini_place = Some(placement));
}

fn mini_placement() -> Option<Placement> {
    DESKTOP.with_borrow(|d| d.mini_place.clone())
}

/// Whether the main window is open rather than hidden in the tray.
pub fn shown() -> bool {
    VISIBLE.get()
}

/// Whether the main window is on screen, neither hidden in the tray nor minimized.
pub fn visible() -> bool {
    if !VISIBLE.get() {
        return false;
    }
    let mut minimized = false;
    super::with_presenter(|p| {
        minimized = p
            .window()
            .and_then(|w| w.window().with_winit_window(Window::is_minimized))
            .flatten()
            .unwrap_or(false);
    });
    !minimized
}

/// Whether painting can wait because nobody sees the window; `come_back` makes up for it.
pub fn unseen() -> bool {
    let unseen = !visible();
    if unseen {
        MISSED.set(true);
    }
    unseen
}

fn renew_motion() {
    crate::os::motion::renew(|| super::later(|p| p.apply_settings()));
}

/// Adds the tray icon and starts the clipboard watch.
pub fn install(_p: &std::rc::Rc<Presenter>) {
    renew_motion();
    let build = || {
        let mut items = Vec::new();
        super::with_presenter(|p| items = p.tray_items());
        items
    };
    tray::install("Sağanak", build, |event| {
        super::later(move |p| match event {
            TrayEvent::Show => p.show_window(),
            TrayEvent::Notification => p.open_notified(),
            TrayEvent::Command(id) => {
                if let Some(cmd) = Command::from_id(id) {
                    p.tray_command(cmd);
                }
            }
        });
    });
    let timer = slint::Timer::default();
    let ticks = Cell::new(0_u32);
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
        let tick = ticks.get().wrapping_add(1);
        ticks.set(tick);
        if !visible() {
            return;
        }
        super::later(move |p| {
            p.come_back();
            p.check_clipboard();
            if tick.is_multiple_of(15) {
                p.check_missing();
                p.requests_tick();
            }
        });
    });
    DESKTOP.with_borrow_mut(|d| {
        d.clipboard_seq = clipboard_seq();
        d.clipboard_timer = Some(timer);
    });
}

/// Changes a window's scale. It keeps its size on the screen and lays itself out in the room that leaves, or, when it
/// `grows`, takes the size that shows as much as before.
pub fn rescale(window: &slint::Window, factor: f32, grows: bool) {
    let (size, before) = (window.size(), window.scale_factor());
    if (before - factor).abs() <= 0.001 {
        return;
    }
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: factor });
    if size.width == 0 || size.height == 0 {
        return;
    }
    if grows {
        window.set_size(size.to_logical(before).to_physical(factor));
    } else {
        window.dispatch_event(WindowEvent::Resized {
            size: size.to_logical(factor),
        });
    }
}

/// Calls `then` once the system has made its own window for a shown one, which `show` only asks for.
pub(super) fn when_ready<W: ComponentHandle + 'static>(
    w: &W,
    then: impl FnOnce(&std::rc::Rc<Presenter>, &W) + 'static,
) {
    let weak = w.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(w) = weak.upgrade() else { return };
        if w.window().winit_window().await.is_ok() && w.window().is_visible() {
            crate::os::dpi::note_window(w.window().scale_factor());
            super::with_presenter(|p| then(p, &w));
        }
    });
}

/// The interface size setting, in percent, on top of a screen's scale.
#[allow(clippy::cast_possible_truncation)]
fn scaled(screen: f64, ui_scale: u16) -> f32 {
    (screen * f64::from(ui_scale) / 100.0) as f32
}

impl Presenter {
    pub fn show_window(&self) {
        let Some(w) = self.window() else { return };
        let opens = !w.window().is_visible();
        if MISSED.replace(false) {
            self.rebuild();
        }
        let _ = w.show();
        if opens && let Some(placement) = window_places::placement() {
            placement.maximize(w.window());
        }
        VISIBLE.set(true);
        tray::look_for_host(1, || super::later(|p| p.show_without_tray()));
        renew_motion();
        when_ready(&w, |p, w| p.window_ready(w));
        self.extension_window_shown();
        self.check_clipboard();
        self.check_missing();
        self.refresh_stats();
        self.refresh_logs();
        self.refresh_detail_logs(true);
        self.show_detail();
    }

    /// Paints what was left out while nobody could see the window.
    pub fn come_back(&self) {
        if MISSED.get() && visible() {
            MISSED.set(false);
            self.rebuild();
            self.refresh_stats();
            self.refresh_logs();
            self.refresh_detail_logs(true);
        }
    }

    /// Does what needs the system's own window, which `show` only asks for.
    fn window_ready(&self, w: &crate::AppWindow) {
        self.apply_ui_scale();
        window_places::note_first(w);
        if let Some(hwnd) = crate::os::hwnd(w.window()) {
            crate::os::raise(hwnd);
            let first = DESKTOP.with_borrow_mut(|d| {
                if d.taskbar.is_none() {
                    d.taskbar = Taskbar::new(hwnd);
                }
                !std::mem::replace(&mut d.drop_target, true)
            });
            #[cfg(windows)]
            if first {
                install_drop(w, hwnd);
            }
            #[cfg(not(windows))]
            let _ = first;
        }
        self.own_add_window();
        let add = self.adding.window().filter(|a| a.window().is_visible());
        if let Some(hwnd) = add.and_then(|a| crate::os::hwnd(a.window())) {
            crate::os::raise(hwnd);
        }
        self.paint_title_bars();
        self.update_taskbar();
    }

    pub fn hide_window(&self) {
        self.close_settings();
        self.close_update();
        self.set_add_owner(None);
        if let Some(w) = self.window() {
            if let Some(placement) = window_places::placement() {
                placement.remember(w.window());
            }
            DESKTOP.with_borrow_mut(|d| {
                d.taskbar = None;
                d.drop_target = false;
            });
            let _ = w.hide();
            self.place_next_window(&w);
        }
        VISIBLE.set(false);
        if let Some(w) = self.window() {
            super::details::clear_preview(&w.global::<crate::DetailState>());
        }
        self.be_findable(false);
        Self::tray_hint_once();
    }

    pub fn handle_message(self: &std::rc::Rc<Self>, message: Message) {
        match message {
            Message::Ping
            | Message::List
            | Message::Control { .. }
            | Message::Add(_)
            | Message::SendTo { .. }
            | Message::VideoFormats { .. }
            | Message::VideoDownload { .. } => {}
            Message::Show => self.show_window(),
            Message::Open { links } => {
                if let Some(request) = saganak_ipc::AddMessage::of_urls(links).request() {
                    self.adding.open(request.into(), self.decimal());
                }
            }
            Message::Share { files } => {
                let files: Vec<_> = files.into_iter().map(std::path::PathBuf::from).collect();
                self.send_paths(files);
            }
            Message::OpenPage(page) => self.open_collector(Some(page.page)),
            Message::Verified {
                token,
                url,
                cookies,
                user_agent,
            } => {
                let decimal = self.decimal();
                self.adding.verified(
                    &token,
                    url.as_deref(),
                    cookies.as_deref(),
                    user_agent.as_deref(),
                    decimal,
                );
            }
        }
    }

    /// The total progress of running downloads on the taskbar button.
    pub(super) fn update_taskbar(&self) {
        let progress = {
            let s = self.state.borrow();
            let (mut running, mut waiting) = (None, None);
            for d in &s.items {
                let sum = match d.status {
                    Status::Connecting | Status::Downloading | Status::Merging => &mut running,
                    Status::WaitingNetwork => &mut waiting,
                    _ => continue,
                };
                let live = s.live.get(&d.id);
                let (done, total) = sum.get_or_insert((0_u64, 0_u64));
                *done += live.map_or(d.downloaded_bytes, |l| l.downloaded);
                *total += live.and_then(|l| l.total).or(d.total_bytes).unwrap_or(0);
            }
            let settings = self.settings.borrow();
            let wanted = keeps_awake(&s.items, &settings) || settings.prevent_sleep && !s.sending.is_empty();
            if let Some(on) = awake_change(AWAKE.get(), wanted) {
                AWAKE.set(on);
                crate::os::power::stay_awake(on);
            }
            if let Some((done, total)) = running {
                Progress::Running { done, total }
            } else if let Some((done, total)) = waiting {
                Progress::Paused { done, total }
            } else {
                Progress::None
            }
        };
        DESKTOP.with_borrow(|d| {
            if let Some(t) = &d.taskbar {
                t.set(progress);
            }
        });
        self.update_mini();
    }

    /// Opens or closes the mini window to follow the setting.
    pub(super) fn apply_mini(&self) {
        let wanted = self.settings.borrow().mini_window;
        let open = DESKTOP.with_borrow(|d| d.mini.is_some());
        if wanted && open {
            self.paint_mini();
            return;
        }
        if wanted == open {
            return;
        }
        if !wanted {
            if let Some(mini) = DESKTOP.with_borrow_mut(|d| d.mini.take()) {
                let _ = mini.hide();
            }
            return;
        }
        let Ok(mini) = crate::MiniWindow::new() else { return };
        mini.on_open_main(|| super::with_presenter(|p| p.show_window()));
        mini.on_turn_off(|| super::with_presenter(|p| p.setting_bool("mini-window", false)));
        let handle = mini.as_weak();
        mini.on_dragged(move |dx, dy| {
            let Some(mini) = handle.upgrade() else { return };
            let window = mini.window();
            let scale = window.scale_factor();
            let at = window.position();
            #[allow(clippy::cast_possible_truncation)]
            window.set_position(slint::PhysicalPosition::new(
                at.x + (dx * scale).round() as i32,
                at.y + (dy * scale).round() as i32,
            ));
        });
        let handle = mini.as_weak();
        mini.on_dropped(move || {
            if let (Some(mini), Some(placement)) = (handle.upgrade(), mini_placement()) {
                placement.remember(mini.window());
            }
        });
        window_state::watch(&mini, |_| false);
        if let Some(placement) = mini_placement() {
            placement.restore_place(mini.window());
        }
        let _ = mini.show();
        when_ready(&mini, |p, mini| {
            rescale(mini.window(), p.factor_of(mini.window()), true);
        });
        DESKTOP.with_borrow_mut(|d| d.mini = Some(mini));
        self.paint_mini();
        self.update_mini();
    }

    /// Opens the mini window anew, where the system puts it.
    pub(super) fn reopen_mini(&self) {
        if let Some(placement) = mini_placement() {
            placement.forget();
        }
        if let Some(mini) = DESKTOP.with_borrow_mut(|d| d.mini.take()) {
            let _ = mini.hide();
        }
        self.apply_mini();
    }

    /// The scale of the window's screen with the interface size setting on top of it.
    pub(super) fn factor_of(&self, window: &slint::Window) -> f32 {
        scaled(crate::os::dpi::scale_of(window), self.settings.borrow().ui_scale)
    }

    /// The scale of a window that opens over the middle of `over`, or on the main screen.
    pub(super) fn factor_over(&self, over: Option<Rect>) -> f32 {
        let screen = crate::os::dpi::scale_at(over.map(Rect::middle))
            .or_else(|| self.window().map(|w| crate::os::dpi::scale_of(w.window())))
            .unwrap_or_else(crate::os::dpi::system_scale);
        scaled(screen, self.settings.borrow().ui_scale)
    }

    /// Scales the windows to the interface size setting right away.
    pub(super) fn apply_ui_scale(&self) {
        self.scale_windows(true);
    }

    /// Scales the windows to the screens they are on; the system resizes one that goes to another screen by itself.
    pub fn follow_screens(&self) {
        self.scale_windows(false);
    }

    fn scale_windows(&self, grow: bool) {
        let scale = |window: &slint::Window, grows: bool| rescale(window, self.factor_of(window), grows);
        if let Some(w) = self.window() {
            scale(w.window(), false);
        }
        if let Some(w) = self.adding.window() {
            scale(w.window(), grow && !w.window().is_maximized());
        }
        if let Some(w) = self.settings_window() {
            scale(w.window(), false);
        }
        if let Some(w) = self.share_window() {
            scale(w.window(), false);
        }
        if let Some(w) = self.update_window() {
            scale(w.window(), false);
        }
        DESKTOP.with_borrow(|d| {
            if let Some(mini) = &d.mini {
                scale(mini.window(), grow);
            }
        });
    }

    /// Matches the title bars to the app's light or dark look.
    pub(super) fn paint_title_bars(&self) {
        let system_dark = self.window().is_some_and(|w| w.get_system_dark());
        let (dark, caption) = {
            let s = self.settings.borrow();
            let scheme = crate::theme::scheme(s.theme_mode, s.accent, system_dark);
            let c = scheme.surface;
            (scheme.dark, u32::from(c.2) << 16 | u32::from(c.1) << 8 | u32::from(c.0))
        };
        let main = self.window().and_then(|w| crate::os::hwnd(w.window()));
        let add = self.adding.window().and_then(|w| crate::os::hwnd(w.window()));
        let settings = self.settings_window().and_then(|w| crate::os::hwnd(w.window()));
        let share = self.share_window().and_then(|w| crate::os::hwnd(w.window()));
        let update = self.update_window().and_then(|w| crate::os::hwnd(w.window()));
        for hwnd in [main, add, settings, share, update].into_iter().flatten() {
            crate::os::set_dark_title_bar(hwnd, dark, Some(caption));
        }
    }

    pub(super) fn paint_mini(&self) {
        let system_dark = self.window().is_some_and(|w| w.get_system_dark());
        let s = self.settings.borrow();
        let scheme = crate::theme::scheme(s.theme_mode, s.accent, system_dark);
        DESKTOP.with_borrow(|d| {
            if let Some(mini) = &d.mini {
                crate::locale::dress(&mini.global());
                super::paint_theme(&mini.global::<crate::Theme>(), &scheme, &s);
            }
        });
    }

    fn update_mini(&self) {
        if DESKTOP.with_borrow(|d| d.mini.is_none()) {
            return;
        }
        let (speed, running, done, total) = {
            let s = self.state.borrow();
            let running: Vec<_> = s.items.iter().filter(|d| d.status.is_running()).collect();
            let speed: u64 = running.iter().filter_map(|d| s.live.get(&d.id)).map(|l| l.speed).sum();
            let done: u64 = running
                .iter()
                .map(|d| s.live.get(&d.id).map_or(d.downloaded_bytes, |l| l.downloaded))
                .sum();
            let total: u64 = running
                .iter()
                .map(|d| s.live.get(&d.id).and_then(|l| l.total).or(d.total_bytes).unwrap_or(0))
                .sum();
            (speed, running.len(), done, total)
        };
        let (decimal, bits, _) = self.formats();
        let summary = texts().get("mini_summary", &[&running]);
        DESKTOP.with_borrow(|d| {
            let Some(mini) = &d.mini else { return };
            mini.set_active(running > 0);
            mini.set_speed(saganak_domain::format::speed(speed, bits, decimal).into());
            mini.set_summary(if running > 0 {
                summary.into()
            } else {
                slint::SharedString::new()
            });
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            mini.set_progress(if total > 0 {
                (done as f64 / total as f64) as f32
            } else {
                0.0
            });
        });
    }

    fn check_clipboard(&self) {
        if !visible() || !self.settings.borrow().clipboard_detection {
            return;
        }
        // There every look reads the whole text, which can ask another program for it.
        #[cfg(not(windows))]
        if !self.window().is_some_and(|w| crate::os::is_active(w.window())) {
            return;
        }
        let seq = clipboard_seq();
        if DESKTOP.with_borrow(|d| d.clipboard_seq == seq) {
            return;
        }
        DESKTOP.with_borrow_mut(|d| d.clipboard_seq = seq);
        let Some(link) = crate::clipboard::text().and_then(|t| clipboard_link(&t)) else {
            return;
        };
        let known = self.state.borrow().items.iter().any(|d| d.url == link);
        if known || DESKTOP.with_borrow(|d| d.offered.as_deref() == Some(link.as_str())) {
            return;
        }
        DESKTOP.with_borrow_mut(|d| d.offered = Some(link.clone()));
        if let Some(w) = self.window() {
            w.set_clipboard_url(link.into());
        }
    }

    #[cfg(feature = "torrent")]
    pub(super) fn open_torrent_files(&self) {
        let Some(w) = self.window() else { return };
        let dialog = rfd::AsyncFileDialog::new().add_filter("Torrent", &["torrent"]);
        pick_all(w.window(), dialog, Ask::Files, |p, files| {
            let paths: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
            p.open_links(paths.join("\n"));
        });
    }

    pub(super) fn clipboard_download(&self) {
        let Some(w) = self.window() else { return };
        let link = w.get_clipboard_url().to_string();
        w.set_clipboard_url("".into());
        self.adding.open(
            Request {
                text: link,
                ..Request::default()
            },
            self.decimal(),
        );
    }

    pub(super) fn clipboard_ignore(&self) {
        if let Some(w) = self.window() {
            w.set_clipboard_url("".into());
        }
    }
}

impl Presenter {
    /// Every download finished with a finish action chosen: it runs after a countdown the user can stop.
    pub(super) fn all_done(&self, action: WhenDone) {
        let Some(w) = self.window() else { return };
        self.paint_when_done(&w);
        let index = WhenDone::ALL.iter().position(|a| *a == action).unwrap_or(0);
        self.show_window();
        w.set_ending(i32::try_from(index).unwrap_or(0));
        w.set_ending_seconds(ENDING_SECONDS);
        ENDING.with(|(timer, state)| {
            state.set(Some((action, ENDING_SECONDS)));
            timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), || {
                let left = ENDING.with(|(_, s)| {
                    let (a, n) = s.get()?;
                    s.set(Some((a, n - 1)));
                    Some(n - 1)
                });
                super::later(move |p| match left {
                    Some(n) if n <= 0 => p.end_action(true),
                    Some(n) => {
                        if let Some(w) = p.window() {
                            w.set_ending_seconds(n);
                        }
                    }
                    None => {}
                });
            });
        });
    }

    /// Runs the waiting finish action now, or drops it.
    pub(super) fn end_action(&self, run: bool) {
        if run {
            self.finish_deletes();
        }
        let action = ENDING.with(|(timer, state)| {
            timer.stop();
            state.take().map(|(a, _)| a)
        });
        if let Some(w) = self.window() {
            w.set_ending(0);
        }
        match action {
            Some(WhenDone::Quit) if run => {
                tray::remove();
                let _ = slint::quit_event_loop();
            }
            Some(a) if run => crate::os::power::carry_out(a),
            _ => {}
        }
    }
}

/// Opens the add form with links dropped from other apps, or the window that sends files, and shows a cover while they
/// hover.
#[cfg(windows)]
fn install_drop(w: &crate::AppWindow, hwnd: isize) {
    use slint::Model;

    use crate::os::drop::{Dropped, Hover};

    let hover = w.as_weak();
    let dropped = w.as_weak();
    let sends = w.as_weak();
    crate::os::drop::install(
        hwnd,
        crate::os::drop::Handlers {
            hover: Box::new(move |over| {
                if let Some(w) = hover.upgrade() {
                    let files = if let Hover::Files(n) = over { n } else { 0 };
                    w.set_drop_files(i32::try_from(files).unwrap_or(i32::MAX));
                    w.set_drop_hover(over != Hover::None);
                }
            }),
            dropped: Box::new(move |what| {
                let weak = dropped.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || match what {
                    Dropped::Links(text) => {
                        if let Some(w) = weak.upgrade() {
                            w.invoke_add(text.into());
                        }
                    }
                    Dropped::Files(files) => super::with_presenter(|p| p.send_paths(files)),
                });
            }),
            sends: Box::new(move || {
                sends.upgrade().is_some_and(|w| {
                    let any = w.global::<crate::DevicesState>().get_file_targets().row_count() > 0;
                    any && !w.get_modal_open()
                })
            }),
            files_only: false,
        },
    );
}

/// Every file dropped on the window that sends them is one to send, also a list of links or a torrent.
#[cfg(windows)]
pub(super) fn install_share_drop(w: &crate::ShareWindow, hwnd: isize) {
    use crate::os::drop::{Dropped, Handlers, Hover};

    let hover = w.as_weak();
    crate::os::drop::install(
        hwnd,
        Handlers {
            hover: Box::new(move |over| {
                if let Some(w) = hover.upgrade() {
                    let files = if let Hover::Files(n) = over { n } else { 0 };
                    w.set_drop_files(i32::try_from(files).unwrap_or(i32::MAX));
                    w.set_drop_hover(over != Hover::None);
                }
            }),
            dropped: Box::new(|what| {
                if let Dropped::Files(files) = what {
                    super::later(move |p| p.send_paths(files));
                }
            }),
            sends: Box::new(|| true),
            files_only: true,
        },
    );
}

/// Links dropped on the add window open after the form in it, like others that come while it is open.
#[cfg(windows)]
pub(super) fn install_add_drop(w: &crate::AddWindow, hwnd: isize) {
    let hover = w.as_weak();
    crate::os::drop::install(
        hwnd,
        crate::os::drop::Handlers {
            hover: Box::new(move |over| {
                if let Some(w) = hover.upgrade() {
                    w.set_drop_hover(over != crate::os::drop::Hover::None);
                }
            }),
            dropped: Box::new(|what| {
                if let crate::os::drop::Dropped::Links(text) = what {
                    super::later(move |p| p.open_links(text));
                }
            }),
            sends: Box::new(|| false),
            files_only: false,
        },
    );
}

/// Whether the request to stay awake has to be turned on (`Some(true)`) or off (`Some(false)`); `None` when it already
/// matches.
/// Whether something runs that the computer should stay awake for; torrents have a setting of their own.
fn keeps_awake(items: &[Download], settings: &Settings) -> bool {
    items.iter().any(|d| {
        let running = matches!(d.status, Status::Connecting | Status::Downloading | Status::Merging);
        if d.torrent.is_some() {
            settings.torrent_prevent_sleep && (running || d.status.is_seeding())
        } else {
            settings.prevent_sleep && running
        }
    })
}

fn awake_change(held: bool, wanted: bool) -> Option<bool> {
    (held != wanted).then_some(wanted)
}

/// The first link on the clipboard worth offering: a download link, or a magnet or bare torrent hash.
fn clipboard_link(text: &str) -> Option<String> {
    #[cfg(feature = "torrent")]
    if let Some(found) = crate::adding::torrent::source_of(text) {
        use crate::adding::torrent::Detected;
        if let Detected::Magnet(link) | Detected::Hash(link) = found {
            return Some(link);
        }
    }
    crate::add::links(text).into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_to_stay_awake_only_when_that_changes() {
        assert_eq!(awake_change(false, true), Some(true));
        assert_eq!(awake_change(true, true), None);
        assert_eq!(awake_change(true, false), Some(false));
        assert_eq!(awake_change(false, false), None);
    }

    #[test]
    fn torrents_keep_the_computer_awake_by_their_own_setting() {
        let mut d = Download::new("magnet:?", "x", 0);
        let mut s = Settings::default();
        d.status = Status::Seeding;
        d.torrent = Some(saganak_domain::torrent::TorrentSpec::default());
        assert!(keeps_awake(std::slice::from_ref(&d), &s));
        s.torrent_prevent_sleep = false;
        assert!(!keeps_awake(std::slice::from_ref(&d), &s));
        d.torrent = None;
        d.status = Status::Downloading;
        assert!(keeps_awake(std::slice::from_ref(&d), &s));
        s.prevent_sleep = false;
        assert!(!keeps_awake(&[d], &s));
    }

    #[cfg(feature = "torrent")]
    #[test]
    fn magnets_and_hashes_on_the_clipboard_are_offered() {
        assert_eq!(
            clipboard_link("magnet:?xt=urn:btih:abc").as_deref(),
            Some("magnet:?xt=urn:btih:abc")
        );
        let hash = "c12fe1c06bba254a9dc9f519b335aa7c1367a88a";
        assert_eq!(clipboard_link(hash).as_deref(), Some(hash));
        assert_eq!(
            clipboard_link("see https://x.org/a.zip").as_deref(),
            Some("https://x.org/a.zip")
        );
        assert_eq!(clipboard_link("plain words"), None);
    }

    #[test]
    fn the_interface_size_adds_to_the_scale_of_the_screen() {
        for (screen, size, expected) in [(1.0, 100, 1.0), (1.5, 80, 1.2), (1.25, 200, 2.5)] {
            let scale = scaled(screen, size);
            assert!((scale - expected).abs() < 1e-6, "{size}% of {screen} is {scale}");
        }
    }
}
