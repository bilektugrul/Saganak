//! Draws the window without a screen into PNG files under `target/snapshots`, to compare with 0.4.0.

#![allow(clippy::unwrap_used)]

mod devices;
mod files;
mod import;
mod language;
mod network_rules;
mod own_windows;
mod requests;
mod showcase;
mod spoken;
mod torrent;
mod uninstall;
mod update;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use saganak_domain::download::{Download, DownloadId, ErrorKind, Failure, ResumeSupport, Status};
use saganak_domain::format::DurationUnits;
use saganak_domain::queues::WhenDone;
use saganak_domain::segments::SegmentState;
use saganak_domain::settings::{ListColumn, ListDensity, Settings, SortOrder, ThemeMode};
use saganak_service::LiveStats;
use slint::Rgb8Pixel;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::app::desktop::rescale;
use crate::app::details::fill;
use crate::app::settings_page::cat;
use crate::app::settings_window::carry;
use crate::app::ui_row;
use crate::list::table::TableLayout;
use crate::list::{self, Formats};
use crate::window_state::{self, Placement, WindowState};
use crate::{
    AddState, AddWindow, AppWindow, DayCell, DetailState, ImportWindow, LogsWindow, Pick, RequestsWindow,
    SelectionSummary, SettingsState, SettingsWindow, StatsWindow, StreamState, TickRow,
};

struct Headless(Rc<MinimalSoftwareWindow>);

thread_local! {
    /// Drawn from right to left with the pseudo language's long texts.
    static MIRRORED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// What the next window draws on instead of the main window's surface.
    static SECOND: std::cell::RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { std::cell::RefCell::new(None) };
    static CLOCK: std::cell::Cell<std::time::Duration> = const { std::cell::Cell::new(std::time::Duration::ZERO) };
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(SECOND.take().unwrap_or_else(|| Rc::clone(&self.0)) as Rc<dyn WindowAdapter>)
    }

    fn duration_since_start(&self) -> std::time::Duration {
        CLOCK.get()
    }
}

/// Lets `ms` of time pass in steps of a frame, so timers and animations run the same on every run.
pub(super) fn settle(window: &MinimalSoftwareWindow, ms: u64) {
    for _ in 0..ms.div_ceil(16) {
        CLOCK.set(CLOCK.get() + std::time::Duration::from_millis(16));
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|_| {});
    }
}

/// The language the screens are drawn in: Turkish where a test picks it, unless `SAGANAK_SNAPSHOT_LANG` asks for
/// another one, as for the README's screenshots.
fn forced_language() -> Option<String> {
    std::env::var("SAGANAK_SNAPSHOT_LANG").ok().filter(|l| !l.is_empty())
}

fn language(code: &str) {
    if MIRRORED.get() {
        return crate::locale::select("en");
    }
    crate::locale::select(forced_language().as_deref().unwrap_or(code));
}

fn tr_units() -> DurationUnits<'static> {
    if forced_language().is_some() {
        DurationUnits {
            day: "d",
            hour: "h",
            minute: "m",
            second: "s",
        }
    } else {
        DurationUnits {
            day: "g",
            hour: "sa",
            minute: "dk",
            second: "sn",
        }
    }
}

fn pick(turkish: &'static str, english: &'static str) -> &'static str {
    if forced_language().is_some() { english } else { turkish }
}

fn comma() -> char {
    if forced_language().is_some() { '.' } else { ',' }
}

fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target");
    match forced_language() {
        _ if MIRRORED.get() => dir.join("snapshots/mirrored"),
        Some(lang) => dir.join(format!("snapshots-{lang}")),
        None => dir.join("snapshots"),
    }
}

pub(super) fn save(window: &MinimalSoftwareWindow, name: &str, width: u32, height: u32) -> Vec<Rgb8Pixel> {
    window.set_size(slint::PhysicalSize::new(width, height));
    settle(window, 400);
    let pixels = render(window, width, height);
    if std::env::var_os("CI").is_some() {
        return pixels;
    }
    std::fs::create_dir_all(out_dir()).unwrap();
    let file = std::fs::File::create(out_dir().join(name)).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    writer.write_image_data(&bytes).unwrap();
    pixels
}

/// Draws the window as it is now, without letting time pass.
fn render(window: &MinimalSoftwareWindow, width: u32, height: u32) -> Vec<Rgb8Pixel> {
    let mut pixels = Vec::new();
    for _ in 0..3 {
        pixels = render_once(window, width, height);
    }
    pixels
}

fn render_once(window: &MinimalSoftwareWindow, width: u32, height: u32) -> Vec<Rgb8Pixel> {
    let w = width as usize;
    let mut pixels = vec![Rgb8Pixel::default(); w * height as usize];
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    window.draw_if_needed(|r| {
        r.render(&mut pixels, w);
    });
    pixels
}

/// The longest unbroken run of `color` down the column at `x`.
fn column_run(pixels: &[Rgb8Pixel], width: u32, x: u32, color: slint::Color) -> usize {
    let same = |p: &Rgb8Pixel| p.r == color.red() && p.g == color.green() && p.b == color.blue();
    let (mut best, mut run) = (0, 0);
    for p in pixels.iter().skip(x as usize).step_by(width as usize) {
        run = if same(p) { run + 1 } else { 0 };
        best = best.max(run);
    }
    best
}

/// What a new install on the desktop looks like.
pub(super) fn desktop(theme_mode: ThemeMode) -> Settings {
    let mut s = Settings {
        theme_mode,
        ..Settings::default()
    };
    crate::window_state::desktop_defaults(&mut s);
    s
}

pub(super) fn item(id: i64, name: &str, status: Status, total: u64, downloaded: u64) -> Download {
    let mut d = Download::new(format!("https://example.com/{name}"), name, id);
    d.id = DownloadId(id);
    d.status = status;
    d.total_bytes = Some(total);
    d.downloaded_bytes = downloaded;
    d.probed = true;
    d.resume_support = ResumeSupport::Supported;
    d
}

fn tick_row(index: i32, text: &str, second: &str, checked: bool) -> TickRow {
    TickRow {
        index,
        number: (index + 1).to_string().into(),
        text: text.into(),
        second: second.into(),
        available: true,
        checked,
        label: format!("{text}, {second}").into(),
        ..TickRow::default()
    }
}

pub(super) fn show(
    window: &AppWindow,
    items: &[(Download, Option<LiveStats>)],
    decimal: char,
    units: DurationUnits<'_>,
) {
    let f = Formats {
        decimal,
        bits: false,
        units,
    };
    let rows: Vec<_> = items
        .iter()
        .map(|(d, l)| ui_row(d, l.as_ref(), false, false, &f))
        .collect();
    let all: Vec<Download> = items.iter().map(|(d, _)| d.clone()).collect();
    let counts = list::counts(&all, &BTreeSet::new());
    window.set_rows(ModelRc::new(VecModel::from(rows)));
    window.set_categories_present(ModelRc::default());
    crate::app::sidebar::paint_counts(window, &counts, &counts, 3, &[], None);
    let total = saganak_i18n::texts().get("status_downloads", &[&all.len()]);
    window.set_status_count(total.into());
}

/// The main window without a presenter behind it.
pub(super) fn open() -> (Rc<MinimalSoftwareWindow>, AppWindow) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(Rc::clone(&window)))).unwrap();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    window.set_size(slint::PhysicalSize::new(1180, 760));
    crate::menu_keys::install(&app.global());
    dress(&app, &desktop(ThemeMode::Dark));
    (window, app)
}

/// The add window without a presenter behind it, with the form open in it.
pub(super) fn open_add(theme_mode: ThemeMode) -> (Rc<MinimalSoftwareWindow>, AddWindow) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    SECOND.set(Some(Rc::clone(&window)));
    let add = AddWindow::new().unwrap();
    add.show().unwrap();
    crate::menu_keys::install(&add.global());
    let locale = add.global::<crate::Locale>();
    crate::locale::dress(&locale);
    if MIRRORED.get() {
        locale.set_rtl(true);
    }
    let s = desktop(theme_mode);
    let scheme = crate::theme::scheme(s.theme_mode, s.accent, false);
    crate::app::paint_theme(&add.global(), &scheme, &s);
    add.invoke_paint_widgets(if theme_mode == ThemeMode::Light { 1 } else { 2 });
    add.global::<AddState>().set_adding(true);
    window.set_size(slint::PhysicalSize::new(640, 500));
    settle(&window, 50);
    (window, add)
}

fn paint_settings_window(w: &SettingsWindow, theme_mode: ThemeMode) {
    let s = desktop(theme_mode);
    let scheme = crate::theme::scheme(s.theme_mode, s.accent, false);
    crate::app::paint_theme(&w.global(), &scheme, &s);
    w.invoke_paint_widgets(if theme_mode == ThemeMode::Light { 1 } else { 2 });
}

/// The settings window without a presenter behind it.
pub(super) fn open_settings(
    theme_mode: ThemeMode,
    prepare: impl FnOnce(&SettingsWindow),
) -> (Rc<MinimalSoftwareWindow>, SettingsWindow) {
    open_settings_sized(theme_mode, (1000, 720), prepare)
}

/// Its state is prepared before the page is there, as the presenter does it.
fn open_settings_sized(
    theme_mode: ThemeMode,
    (width, height): (u32, u32),
    prepare: impl FnOnce(&SettingsWindow),
) -> (Rc<MinimalSoftwareWindow>, SettingsWindow) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    SECOND.set(Some(Rc::clone(&window)));
    let w = SettingsWindow::new().unwrap();
    crate::menu_keys::install(&w.global());
    let locale = w.global::<crate::Locale>();
    crate::locale::dress(&locale);
    if MIRRORED.get() {
        locale.set_rtl(true);
    }
    paint_settings_window(&w, theme_mode);
    prepare(&w);
    w.show().unwrap();
    window.set_size(slint::PhysicalSize::new(width, height));
    w.set_ready(true);
    settle(&window, 50);
    (window, w)
}

/// Gives a window beside the main one its language and look, and returns how its widgets are painted.
fn dress_own(locale: &crate::Locale<'_>, theme: &crate::Theme<'_>, theme_mode: ThemeMode) -> i32 {
    crate::locale::dress(locale);
    if MIRRORED.get() {
        locale.set_rtl(true);
    }
    let s = desktop(theme_mode);
    let scheme = crate::theme::scheme(s.theme_mode, s.accent, false);
    crate::app::paint_theme(theme, &scheme, &s);
    if theme_mode == ThemeMode::Light { 1 } else { 2 }
}

fn dress_stats(w: &StatsWindow, theme_mode: ThemeMode) {
    w.invoke_paint_widgets(dress_own(&w.global(), &w.global(), theme_mode));
}

/// A window beside the main one at its first size, without a presenter behind it.
macro_rules! open_own {
    ($window:ident, $theme_mode:expr, $width:expr, $height:expr) => {{
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        SECOND.set(Some(Rc::clone(&window)));
        let w = $window::new().unwrap();
        w.show().unwrap();
        crate::menu_keys::install(&w.global());
        w.invoke_paint_widgets(dress_own(&w.global(), &w.global(), $theme_mode));
        window.set_size(slint::PhysicalSize::new($width, $height));
        settle(&window, 50);
        (window, w)
    }};
}

fn open_stats(theme_mode: ThemeMode) -> (Rc<MinimalSoftwareWindow>, StatsWindow) {
    open_own!(StatsWindow, theme_mode, 980, 740)
}

fn open_requests(theme_mode: ThemeMode) -> (Rc<MinimalSoftwareWindow>, RequestsWindow) {
    open_own!(RequestsWindow, theme_mode, 900, 560)
}

fn open_logs(theme_mode: ThemeMode) -> (Rc<MinimalSoftwareWindow>, LogsWindow) {
    open_own!(LogsWindow, theme_mode, 1000, 640)
}

fn open_import(theme_mode: ThemeMode) -> (Rc<MinimalSoftwareWindow>, ImportWindow) {
    open_own!(ImportWindow, theme_mode, 860, 640)
}

/// The window with these settings, as the presenter paints it.
pub(super) fn dress(app: &AppWindow, s: &Settings) {
    crate::app::apply_settings(app, s);
    crate::app::table::paint_columns(app, s, &TableLayout::default());
    crate::app::status_bar::paint_limits(app, s.global_speed_limit, false, comma());
    crate::app::status_bar::paint_when_done(app, WhenDone::Nothing);
    app.set_status_down("0 KB/s".into());
    app.set_status_up("0 KB/s".into());
}

/// The dark window with one download in its list, the start of most tests.
pub(super) fn open_dark() -> (Rc<MinimalSoftwareWindow>, AppWindow) {
    let (window, app) = open();
    language("tr");
    dress(&app, &desktop(ThemeMode::Dark));
    let name = pick("Bones 4.Sezon 14.Bölüm (1080p).mp4", "Bones S04E14 (1080p).mp4");
    show(
        &app,
        &[(item(3, name, Status::Review, 0, 0), None)],
        comma(),
        tr_units(),
    );
    app.set_selected_id(-1);
    (window, app)
}

#[test]
fn renders_the_details() {
    let (window, app) = open_dark();
    render_details(&app, &window);
    render_stream(&app, &window);
    render_merging(&app, &window);
}

#[test]
fn renders_the_statistics() {
    let _main = open_dark();
    let (window, w) = open_stats(ThemeMode::Dark);
    render_stats(&w, &window);
}

#[test]
fn renders_the_log() {
    let _main = open_dark();
    let (window, w) = open_logs(ThemeMode::Dark);
    render_logs(&w, &window);
}

#[test]
fn the_menu_of_a_record_opens_by_keys() {
    let _main = open_dark();
    let (window, w) = open_logs(ThemeMode::Dark);
    check_log_menu(&w, &window);
}

#[test]
fn renders_the_settings() {
    let _main = open_dark();
    let (window, w) = open_settings(ThemeMode::Light, fill_settings);
    render_settings(&w, &window);
    paint_settings_window(&w, ThemeMode::Dark);
    fill_offer(&w.global());
    check_settings_tab_order(&w, &window);
}

#[test]
fn the_settings_window_answers_keys() {
    let _main = open_dark();
    let (window, w) = open_settings(ThemeMode::Dark, fill_settings);
    check_settings_keys(&w, &window);
}

#[test]
fn the_window_reset_asks_first() {
    let _main = open_dark();
    let (window, w) = open_settings(ThemeMode::Dark, fill_settings);
    check_window_reset(&w, &window);
}

#[test]
fn a_reset_place_is_not_written_back() {
    let (_surface, app) = open_dark();
    let db = Arc::new(saganak_store::Database::open_in_memory().unwrap());
    let old = WindowState {
        x: -1200,
        y: 40,
        width: 1400,
        height: 900,
        maximized: true,
    };
    window_state::save(&db, window_state::MAIN, old);
    let placement = Placement::load(Arc::clone(&db), window_state::MAIN);
    let on_close = placement.clone();
    placement.maximize(app.window());
    assert!(app.window().is_maximized());

    placement.forget();
    let forgotten = window_state::load(&db, window_state::MAIN);
    window_state::put_back(app.window(), slint::PhysicalSize::new(1180, 760), None);
    on_close.remember(app.window());
    let kept = window_state::load(&db, window_state::MAIN).unwrap();
    assert_eq!(
        (forgotten, kept.width, kept.height, kept.maximized),
        (None, 1180, 760, false),
        "nothing is stored, then only the new place"
    );
}

#[test]
fn a_first_window_closed_maximized_keeps_its_own_size() {
    let (_surface, app) = open_dark();
    let db = Arc::new(saganak_store::Database::open_in_memory().unwrap());
    let placement = Placement::load(Arc::clone(&db), window_state::MAIN);
    placement.note_first(app.window());
    assert_eq!(window_state::load(&db, window_state::MAIN), None, "noted, not stored");
    app.window().set_maximized(true);
    app.window().set_size(slint::PhysicalSize::new(1920, 1040));
    placement.note_first(app.window());
    placement.remember(app.window());
    let kept = window_state::load(&db, window_state::MAIN).unwrap();
    assert_eq!((kept.width, kept.height, kept.maximized), (1180, 760, true));
}

#[test]
fn reset_sizes_of_the_add_window_are_not_written_back() {
    use crate::add_window::{Shape, Sizes};
    use crate::app::Presenter;
    use crate::app::add_window::{forget_sizes, note_given, put_back_add_window};
    let _main = open_dark();
    let (_surface, add) = open_add(ThemeMode::Dark);
    let db = Arc::new(saganak_store::Database::open_in_memory().unwrap());
    window_state::install_add_sizes(Arc::clone(&db));
    let stored = || {
        let kept = db.values().with_prefix("desktop.add").unwrap();
        serde_json::from_str::<Sizes>(&kept[0].1).unwrap()
    };
    note_given(Shape::File, (640.0, 500.0));
    add.window().set_size(slint::PhysicalSize::new(900, 700));
    Presenter::remember_add_window(&add);
    let mut given = Sizes::default();
    given.keep(Shape::File, (900.0, 700.0));
    assert_eq!(stored(), given);

    forget_sizes();
    assert_eq!(stored(), Sizes::default());
    put_back_add_window(&add, None, 1.0);
    assert_eq!(add.window().size(), slint::PhysicalSize::new(640, 500));
    Presenter::remember_add_window(&add);
    assert_eq!(stored(), Sizes::default(), "closing it keeps no size");
}

#[test]
fn settings_come_back_to_their_place() {
    let (_window, app) = open_dark();
    check_settings_place(&app);
}

#[test]
fn renders_the_dialogs() {
    let (window, app) = open_dark();
    dress(&app, &desktop(ThemeMode::Light));
    render_collector();
    render_diagnose(&app, &window);
    render_extension_offer(&app, &window);
}

#[test]
fn renders_the_add_window() {
    let (window, app) = open_dark();
    render_add(&app);
    render_schedule(&app, &window);
}

#[test]
fn the_add_window_answers_keys() {
    let _main = open_dark();
    check_add_keys();
}

#[test]
fn shortcuts_do_what_they_should() {
    let (window, app) = open_dark();
    check_root_keys(&app, &window);
}

#[test]
fn dialogs_answer_keys() {
    let (window, app) = open_dark();
    check_dialog_keys(&app, &window);
    check_tooltip(&app, &window);
}

#[test]
fn the_list_answers_keys_and_the_mouse() {
    let (window, app) = open_dark();
    check_list_keys(&app, &window);
    check_list_input(&app, &window);
    check_long_list(&app, &window);
}

#[test]
fn the_row_menu_answers_keys() {
    let (window, app) = open_dark();
    check_menu_keys(&app, &window);
    check_multi_menu(&app, &window);
}

#[test]
fn enter_in_a_single_line_field_downloads() {
    use slint::platform::Key;
    let _main = open_dark();
    let (window, w) = open_add(ThemeMode::Dark);
    let add = w.global::<AddState>();
    let submitted = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&submitted);
    add.on_submit(move || count.set(count.get() + 1));
    add.set_link_count(1);
    add.set_probe_state(3);
    add.set_connections(8);
    settle(&window, 100);
    tab_until(&window, Key::UpArrow, || add.get_connections() == 9);
    press(&window, Key::Return);
    assert_eq!(submitted.get(), 1);
    chord(&window, &[Key::Control], &SharedString::from(Key::Return));
    assert_eq!(submitted.get(), 2, "Ctrl+Enter downloads once too");
}

#[test]
fn the_table_header_sorts_and_resizes() {
    let (window, app) = open_dark();
    check_table_header(&app, &window);
    check_name_width(&app);
}

#[test]
fn a_new_interface_size_fits_the_window_at_once() {
    let (window, app) = open_dark();
    settle(&window, 600);
    let size = slint::PhysicalSize::new(1770, 1140);
    rescale(app.window(), 1.5, true);
    assert_eq!(app.window().size(), size, "a small window grows with what it shows");
    rescale(app.window(), 1.0, false);
    assert_eq!(app.window().size(), size, "the main window keeps its size");
    settle(&window, 600);
    let at_once = render_once(&window, 1770, 1140);
    window.set_size(size);
    settle(&window, 600);
    assert!(
        at_once == render_once(&window, 1770, 1140),
        "resizing changes nothing more"
    );
}

#[test]
fn renders_the_layouts() {
    let (window, app) = open_dark();
    check_layouts(&app, &window);
}

#[test]
fn tab_reaches_the_list() {
    let (window, app) = open_dark();
    check_list_tab_order(&app, &window);
}

#[test]
fn renders_the_list() {
    let (window, app) = open();

    language("tr");
    dress(&app, &desktop(ThemeMode::Dark));
    let tr = tr_units();
    show(
        &app,
        &[(item(1, "file.bin", Status::Completed, 8 << 20, 8 << 20), None)],
        ',',
        tr,
    );
    save(&window, "desktop.png", 1180, 760);

    crate::locale::select("en");
    dress(&app, &desktop(ThemeMode::Light));
    let live = LiveStats {
        downloaded: 1_350 << 20,
        total: Some(4_200 << 20),
        speed: 18 << 20,
        eta: Some(158),
        connections: 8,
        segments: (0..4)
            .map(|i| {
                let part = 1_050u64 << 20;
                SegmentState {
                    start: i * part,
                    end: Some((i + 1) * part - 1),
                    position: i * part + part / (i + 2),
                }
            })
            .collect(),
        ..LiveStats::default()
    };
    let mut failed = item(4, "dataset.zip", Status::Failed, 900 << 20, 120 << 20);
    failed.failure = Some(Failure {
        kind: ErrorKind::LinkExpired,
        message: None,
    });
    let mut single = item(5, "podcast-episode-128.mp3", Status::Paused, 0, 34 << 20);
    single.total_bytes = None;
    single.resume_support = ResumeSupport::NotSupported;
    let en = DurationUnits {
        day: "d",
        hour: "h",
        minute: "m",
        second: "s",
    };
    show(
        &app,
        &[
            (
                item(
                    2,
                    "ubuntu-26.04-desktop-amd64.iso",
                    Status::Downloading,
                    4_200 << 20,
                    1_350 << 20,
                ),
                Some(live),
            ),
            (
                item(3, "Annual report 2026.pdf", Status::Completed, 3 << 20, 3 << 20),
                None,
            ),
            (failed, None),
            (single, None),
            (item(6, "holiday-photos.7z", Status::Queued, 2_300 << 20, 0), None),
        ],
        '.',
        en,
    );
    save(&window, "list-light.png", 1180, 760);
    render_compact(&app, &window);
}

/// A stream joining its parts at the end: its card shows how far the joining got.
fn render_merging(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let joining = LiveStats {
        downloaded: 1_400 << 20,
        total: Some(1_400 << 20),
        merge: Some(saganak_service::MergeProgress {
            stage: saganak_service::MergeStage::Joining,
            stages: vec![saganak_service::MergeStage::Joining],
            done: 560 << 20,
            total: 1_400 << 20,
            speed: 180 << 20,
            eta: Some(5),
            elapsed_ms: 3_000,
            output_bytes: 0,
            factor: 0.0,
            audio_tracks: 0,
            subtitles: 0,
        }),
        ..LiveStats::default()
    };
    show(
        app,
        &[(
            item(31, "lecture-08.mp4", Status::Merging, 1_400 << 20, 1_400 << 20),
            Some(joining),
        )],
        comma(),
        tr_units(),
    );
    save(window, "list-merging.png", 1180, 760);
}

/// Coming back to the settings finds the page and the category list where they were left.
fn check_settings_place(app: &AppWindow) {
    let open = |left: &SettingsState<'_>| {
        let (window, w) = open_settings_sized(ThemeMode::Dark, (1132, 474), |w| {
            fill_settings(w);
            let st = w.global::<SettingsState>();
            st.set_platform("Windows".into());
            carry(left, &st);
        });
        settle(&window, 200);
        (window, w)
    };
    let kept = app.global::<SettingsState>();
    kept.set_category(cat::CONNECTION);
    let (window, w) = open(&kept);
    let st = w.global::<SettingsState>();
    wheel(&window, 652.0, 300.0, -200.0);
    wheel(&window, 152.0, 300.0, -90.0);
    let (page, list) = (st.get_page_scroll(), st.get_list_scroll());
    assert!(page < -100.0 && list < -50.0, "scrolled to {page} and {list}");
    st.set_ytdlp_busy(true);
    st.set_update_status("0.9.0".into());
    carry(&st, &kept);
    kept.set_ytdlp_busy(false);
    w.hide().unwrap();
    drop(w);

    let (window, w) = open(&kept);
    let st = w.global::<SettingsState>();
    assert_eq!(
        (st.get_category(), st.get_ytdlp_busy(), st.get_update_status().as_str()),
        (cat::CONNECTION, false, "0.9.0"),
        "the page is kept, and work that ended meanwhile has ended"
    );
    let mut places = vec![(st.get_page_scroll(), st.get_list_scroll())];
    for (x, by) in [
        (652.0, -60.0),
        (152.0, 30.0),
        (652.0, -30.0),
        (652.0, 60.0),
        (652.0, -80.0),
    ] {
        wheel(&window, x, 300.0, by);
        places.push((st.get_page_scroll(), st.get_list_scroll()));
    }
    let expected = [
        (page, list),
        (page - 60.0, list),
        (page - 60.0, list + 30.0),
        (page - 90.0, list + 30.0),
        (page - 30.0, list + 30.0),
        (page - 110.0, list + 30.0),
    ];
    assert!(
        places
            .iter()
            .zip(expected)
            .all(|(is, should)| (is.0 - should.0).abs() < 1.0 && (is.1 - should.1).abs() < 1.0),
        "the page and the list went to {places:?} instead of {expected:?}"
    );

    st.set_category(cat::GENERAL);
    settle(&window, 200);
    assert!(st.get_page_scroll().abs() < 1.0, "another page starts at its top");
}

fn wheel(window: &MinimalSoftwareWindow, x: f32, y: f32, delta_y: f32) {
    window.dispatch_event(slint::platform::WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(x, y),
        delta_x: 0.0,
        delta_y,
    });
    settle(window, 1000);
}

/// How many times Tab is pressed on each settings page before the focus ring shows in the category list.
fn settings_tab_stops(w: &SettingsWindow, window: &MinimalSoftwareWindow) -> Vec<i32> {
    let st = w.global::<SettingsState>();
    let primary = w.global::<crate::Theme>().get_primary();
    let ring_in_categories = |pixels: &[Rgb8Pixel]| {
        pixels.chunks(1132).skip(120).any(|row| {
            row[12..212]
                .iter()
                .any(|p| p.r == primary.red() && p.g == primary.green() && p.b == primary.blue())
        })
    };
    let mut stops = Vec::new();
    for category in 0..i32::try_from(cat::COUNT).unwrap() {
        st.set_category(category);
        w.invoke_restore_focus();
        settle(window, 100);
        let mut n = 0;
        loop {
            press(window, slint::platform::Key::Tab);
            if ring_in_categories(&render_once(window, 1132, 760)) {
                break;
            }
            n += 1;
            assert!(n < 60, "Tab never reaches the categories from page {category}");
        }
        stops.push(n);
    }
    stops
}

/// Tab goes from the settings search through every control of the page, then down the category list.
fn check_settings_tab_order(w: &SettingsWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let st = w.global::<SettingsState>();
    fill_settings(w);
    // Some settings aren't there on every system.
    st.set_platform("Windows".into());
    window.set_size(slint::PhysicalSize::new(1132, 760));
    let calls = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    st.on_set_bool(move |k, _| log.borrow_mut().push(k.into()));
    let log = Rc::clone(&calls);
    st.on_set_int(move |k, v| log.borrow_mut().push(format!("{k}={v}")));
    let log = Rc::clone(&calls);
    st.on_update_check(move || log.borrow_mut().push("update-check".into()));
    let log = Rc::clone(&calls);
    w.global::<crate::LanguageState>()
        .on_show(move || log.borrow_mut().push("language".into()));
    let log = Rc::clone(&calls);
    st.on_backup_export(move || log.borrow_mut().push("export".into()));
    let log = Rc::clone(&calls);
    st.on_backup_import(move || log.borrow_mut().push("import".into()));
    let log = Rc::clone(&calls);
    st.on_category_opened(move |c| log.borrow_mut().push(format!("category {c}")));
    let focus_search = || {
        st.set_search_focus(st.get_search_focus() + 1);
        settle(window, 50);
    };

    assert_eq!(
        settings_tab_stops(w, window),
        [
            8, 34, 3, 3, 6, 5, 6, 10, 5, 8, 8, 4, 27, 10, 22, 38, 36, 8, 8, 8, 1, 10, 12, 5
        ],
        "Tab stops from the window to the category list: the search and each page's settings"
    );

    check_updates_page_keys(&st, window, &calls);
    check_backup_page_keys(&st, window, &calls);
    st.set_category(cat::GENERAL);
    settle(window, 100);
    calls.borrow_mut().clear();
    focus_search();
    press(window, Key::Tab);
    press(window, Key::Space);
    assert!(st.get_confirm_reset(), "Reset is in the page's title bar");
    press(window, Key::Escape);
    assert!(!st.get_confirm_reset());
    focus_search();
    press(window, Key::Tab);
    for _ in 0..7 {
        press(window, Key::Tab);
        press(window, Key::Space);
    }
    let mut expected = vec!["language".to_owned()];
    for k in [
        "autostart",
        "close-to-tray",
        "prevent-sleep",
        "clipboard",
        "stats-record",
        "category 0",
    ] {
        expected.push(k.into());
    }
    assert_eq!(
        *calls.borrow(),
        expected,
        "every General setting, then the first category"
    );
    calls.borrow_mut().clear();
    for _ in 1..20 {
        press(window, Key::Tab);
        press(window, Key::Space);
    }
    let all: Vec<String> = (1..20).map(|c| format!("category {c}")).collect();
    assert_eq!(*calls.borrow(), all, "Tab goes down the category list");
    calls.borrow_mut().clear();
    for _ in 0..19 {
        press(window, Key::Backtab);
    }
    press(window, Key::Space);
    press(window, Key::Backtab);
    press(window, Key::Space);
    assert_eq!(
        *calls.borrow(),
        ["category 0", "stats-record"],
        "Shift+Tab from the first category goes back into the page"
    );
    save(window, "settings-focus.png", 1132, 760);
}

fn check_updates_page_keys(
    st: &SettingsState<'_>,
    window: &MinimalSoftwareWindow,
    calls: &std::cell::RefCell<Vec<String>>,
) {
    use slint::platform::Key;
    st.set_category(cat::UPDATES);
    settle(window, 100);
    calls.borrow_mut().clear();
    st.set_search_focus(st.get_search_focus() + 1);
    settle(window, 50);
    press(window, Key::Tab);
    for _ in 0..5 {
        press(window, Key::Tab);
        press(window, Key::Space);
    }
    assert_eq!(
        *calls.borrow(),
        [
            "check-updates",
            "update-channel=0",
            "update-channel=1",
            "update-check",
            "category 0"
        ],
        "every setting of the updates, then the first category"
    );
}

fn check_backup_page_keys(
    st: &SettingsState<'_>,
    window: &MinimalSoftwareWindow,
    calls: &std::cell::RefCell<Vec<String>>,
) {
    use slint::platform::Key;
    st.set_category(cat::IMPORT);
    settle(window, 100);
    calls.borrow_mut().clear();
    st.set_search_focus(st.get_search_focus() + 1);
    settle(window, 50);
    for _ in 0..2 {
        press(window, Key::Tab);
        press(window, Key::Space);
    }
    assert_eq!(
        *calls.borrow(),
        ["export", "import"],
        "the backup comes before other apps"
    );
}

/// Only the button of the question resets the windows; the focus comes back to the row's own button each time.
fn check_window_reset(w: &SettingsWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let st = w.global::<SettingsState>();
    let resets = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&resets);
    st.on_reset_places(move || count.set(count.get() + 1));
    st.set_category(cat::APPEARANCE);
    settle(window, 100);
    st.set_confirm_places(true);
    settle(window, 100);
    save(window, "settings-reset-windows.png", 1000, 720);
    let mut seen = Vec::new();
    for keys in [
        [Key::Escape].as_slice(),
        &[Key::Tab, Key::Tab, Key::Space],
        &[Key::Tab, Key::Space],
    ] {
        for key in keys {
            press(window, *key);
        }
        settle(window, 100);
        let shut = !st.get_confirm_places();
        let done = resets.get();
        press(window, Key::Space);
        seen.push((shut, done, st.get_confirm_places()));
    }
    assert_eq!(
        seen,
        [(true, 0, true), (true, 0, true), (true, 1, true)],
        "shut, resets, asked again from the button: after Escape, Cancel and Reset"
    );
}

/// Escape and the window's shortcuts; none of them reaches the window while something is open over it.
fn check_settings_keys(w: &SettingsWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let calls = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    w.on_cancelled(move || log.borrow_mut().push("close".into()));
    let log = Rc::clone(&calls);
    w.on_window_key(move |a| log.borrow_mut().push(a.into()));
    let log = Rc::clone(&calls);
    w.on_firewall_answer(move |allow| log.borrow_mut().push(format!("allow {allow}")));
    let taken = || std::mem::take(&mut *calls.borrow_mut());
    let mut seen = Vec::new();

    w.invoke_restore_focus();
    press(window, Key::Escape);
    seen.push(("Escape", taken()));
    chord(window, &[Key::Control], "f");
    press(window, Key::Escape);
    seen.push(("Escape in the search", taken()));
    press(window, Key::Escape);
    seen.push(("a second Escape", taken()));
    press(window, Key::Tab);
    press(window, Key::Tab);
    press(window, Key::Escape);
    seen.push(("Escape on a control", taken()));
    for key in ["=", "-", "0", "q", "w"] {
        chord(window, &[Key::Control], key);
    }
    seen.push(("the shortcuts", taken()));

    let st = w.global::<SettingsState>();
    st.set_confirm_reset(true);
    settle(window, 50);
    chord(window, &[Key::Control], "w");
    press(window, Key::Escape);
    let reset_shut = !st.get_confirm_reset();
    seen.push(("a question", taken()));
    press(window, Key::Escape);
    seen.push(("Escape after the question", taken()));
    let languages = w.global::<crate::LanguageState>();
    languages.set_open(true);
    settle(window, 50);
    languages.set_open(false);
    settle(window, 50);
    press(window, Key::Escape);
    seen.push(("Escape after the languages", taken()));
    w.set_firewall_ask(true);
    settle(window, 50);
    press(window, Key::Escape);
    seen.push(("the firewall question", taken()));

    let expected: [(&str, &[&str]); 9] = [
        ("Escape", &["close"]),
        ("Escape in the search", &[]),
        ("a second Escape", &["close"]),
        ("Escape on a control", &[]),
        ("the shortcuts", &["zoom-in", "zoom-out", "zoom-reset", "quit", "close"]),
        ("a question", &[]),
        ("Escape after the question", &["close"]),
        ("Escape after the languages", &["close"]),
        ("the firewall question", &["allow false"]),
    ];
    let expected: Vec<(&str, Vec<String>)> = expected
        .iter()
        .map(|(what, calls)| (*what, calls.iter().map(|c| (*c).to_owned()).collect()))
        .collect();
    assert_eq!((seen, reset_shut), (expected, true));
}

/// Moves the list's keyboard focus the way the presenter does, for tests that step through rows.
fn follow_list_focus(app: &AppWindow, steps: &Rc<std::cell::RefCell<Vec<(i32, bool)>>>) {
    let (weak, log) = (app.as_weak(), Rc::clone(steps));
    app.on_list_step(move |kind, _, _, ctrl| {
        log.borrow_mut().push((kind, ctrl));
        let app = weak.unwrap();
        let rows = app.get_rows();
        let last = i32::try_from(rows.row_count()).unwrap() - 1;
        let now = app.get_focused_row();
        let to = match kind {
            0 if now < 0 => last,
            0 => (now - 1).max(0),
            1 => (now + 1).min(last),
            4 => 0,
            _ => last,
        };
        app.set_focused_row(to);
        for i in 0..rows.row_count() {
            let mut row = rows.row_data(i).unwrap();
            row.focused = i32::try_from(i).unwrap() == to;
            rows.set_row_data(i, row);
        }
    });
}

/// Takes the focus out of the list to the window itself, where Tab starts from.
fn focus_window(app: &AppWindow) {
    let rows = app.get_rows();
    app.set_rows(ModelRc::default());
    app.invoke_restore_focus();
    app.set_rows(rows);
}

/// Tab reaches every filter in the sidebar, the bar and the list; Shift+Tab goes back the same way.
fn check_list_tab_order(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let tr = tr_units();
    show(
        app,
        &[
            (item(21, "ubuntu.iso", Status::Paused, 4 << 30, 1 << 30), None),
            (item(22, "report.pdf", Status::Completed, 3 << 20, 3 << 20), None),
            (item(23, "film.mp4", Status::Queued, 900 << 20, 0), None),
        ],
        ',',
        tr,
    );
    let present: Vec<i32> = app.get_categories_present().iter().collect();
    app.set_selected_count(0);
    app.set_selected_id(-1);
    app.set_summary(SelectionSummary::default());
    app.set_status_filter(0);
    app.set_category_filter(-1);
    app.set_focused_row(-1);
    window.set_size(slint::PhysicalSize::new(1500, 760));
    settle(window, 50);
    let calls = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&calls);
    app.on_add(move |_| log.borrow_mut().push("add".into()));
    let log = Rc::clone(&calls);
    app.on_set_status(move |s| log.borrow_mut().push(format!("status {s}")));
    let log = Rc::clone(&calls);
    app.on_set_category(move |c| log.borrow_mut().push(format!("category {c}")));
    let log = Rc::clone(&calls);
    app.on_list_key(move |k| log.borrow_mut().push(k.into()));
    let log = Rc::clone(&calls);
    app.on_window_key(move |k| log.borrow_mut().push(k.into()));
    let log = Rc::clone(&calls);
    app.on_share_asked(move || log.borrow_mut().push("share".into()));
    let steps = Rc::new(std::cell::RefCell::new(Vec::new()));
    follow_list_focus(app, &steps);
    app.on_list_type(|_| false);

    focus_window(app);
    let folds = app.global::<crate::SideFolds>();
    press(window, Key::Tab);
    press(window, Key::Space);
    assert!(folds.get_status(), "Space folds a group");
    press(window, Key::Space);
    assert!(!folds.get_status());
    let mut expected = Vec::new();
    for s in 0..5 {
        press(window, Key::Tab);
        press(window, Key::Space);
        expected.push(format!("status {s}"));
    }
    press(window, Key::UpArrow);
    press(window, Key::Space);
    expected.push("status 3".to_owned());
    press(window, Key::DownArrow);
    press(window, Key::Tab);
    for c in std::iter::once(-1).chain(present.iter().copied()) {
        press(window, Key::Tab);
        press(window, Key::Space);
        expected.push(format!("category {c}"));
    }
    // The requests, sharing and the three other pages, then the bar: Add, its arrow, the search and More.
    press(window, Key::Tab);
    press(window, Key::Tab);
    press(window, Key::Space);
    expected.push("share".to_owned());
    for _ in 0..4 {
        press(window, Key::Tab);
    }
    press(window, Key::Space);
    expected.push("add".to_owned());
    assert_eq!(*calls.borrow(), expected, "the sidebar and the bar");
    for _ in 0..3 {
        press(window, Key::Tab);
    }
    assert!(steps.borrow().is_empty());

    press(window, Key::Tab);
    assert_eq!(*steps.borrow(), [(4, true)], "into the list at its first row");
    press(window, Key::DownArrow);
    save(window, "focus-tab-row.png", 1500, 760);
    press(window, Key::Tab);
    press(window, Key::Backtab);
    assert_eq!(*steps.borrow(), [(4, true), (1, false)], "Tab leaves the list");
    assert_eq!(app.get_focused_row(), 1, "Shift+Tab comes back to the same row");
    calls.borrow_mut().clear();
    for _ in 0..4 {
        press(window, Key::Backtab);
    }
    press(window, Key::Space);
    assert_eq!(*calls.borrow(), ["add"], "Shift+Tab from the list goes to the bar");
    window.set_size(slint::PhysicalSize::new(1180, 760));
    settle(window, 50);
}

/// Plain letters typed in the list go to the name search; shortcuts don't.
fn check_list_typing(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let typed = Rc::new(std::cell::RefCell::new(String::new()));
    let log = Rc::clone(&typed);
    app.on_list_type(move |t| {
        log.borrow_mut().push_str(&t);
        true
    });
    chord(window, &[], "b");
    chord(window, &[], "r");
    chord(window, &[Key::Control], "x");
    assert_eq!(*typed.borrow(), "br");
}

/// What each key does to the chosen downloads.
fn check_list_keys(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let (enter, delete) = (SharedString::from(Key::Return), SharedString::from(Key::Delete));
    let keys: [(&[Key], &str, &str); 10] = [
        (&[], " ", "toggle"),
        (&[], &enter, "activate"),
        (&[Key::Alt], &enter, "details"),
        (&[], &delete, "delete"),
        (&[Key::Shift], &delete, "delete-files"),
        (&[Key::Control], "c", "copy"),
        (&[Key::Control], "z", "undo"),
        (&[Key::Control], "p", "pause"),
        (&[Key::Control], "r", "resume"),
        (&[Key::Control, Key::Shift], "O", "folder"),
    ];
    let done = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&done);
    app.on_list_key(move |action| log.borrow_mut().push(action.into()));
    app.invoke_restore_focus();
    press(window, Key::DownArrow);
    for (mods, text, _) in keys {
        chord(window, mods, text);
    }
    assert_eq!(*done.borrow(), keys.map(|(_, _, action)| action));
    app.on_list_key(|_| {});
}

/// Arrow keys, clicks, a double click and right clicks in the download list.
fn check_list_input(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let steps = Rc::new(std::cell::RefCell::new(Vec::<(i32, bool, bool)>::new()));
    let log = Rc::clone(&steps);
    app.on_list_step(move |kind, _, shift, ctrl| log.borrow_mut().push((kind, shift, ctrl)));
    app.invoke_restore_focus();
    press(window, Key::DownArrow);
    press(window, Key::DownArrow);
    chord(window, &[Key::Shift], &slint::SharedString::from(Key::DownArrow));
    press(window, Key::End);
    chord(window, &[Key::Control], " ");
    check_list_typing(app, window);
    assert_eq!(
        *steps.borrow(),
        [
            (1, false, false),
            (1, false, false),
            (1, true, false),
            (5, false, false),
            (6, false, true)
        ]
    );
    let clicks = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&clicks);
    app.on_clear_selection(move || log.borrow_mut().push("clear".into()));
    let log = Rc::clone(&clicks);
    app.on_row_clicked(move |_, ctrl, shift| log.borrow_mut().push(format!("click {ctrl} {shift}")));
    let log = Rc::clone(&clicks);
    app.on_row_activated(move |_| log.borrow_mut().push("open".into()));
    app.set_selected_count(0);
    window.set_size(slint::PhysicalSize::new(1180, 760));
    settle(window, 50);
    click(window, 300.0, row_at(0), 1);
    click(window, 300.0, row_at(0), 2);
    click(window, 300.0, row_at(0), 2);
    settle(window, 600);
    click(window, 300.0, 470.0, 1);
    let chosen = ["click false false"; 2];
    let expected = [&chosen[..], &chosen, &chosen, &["open", "clear"]].concat();
    assert_eq!(
        *clicks.borrow(),
        expected,
        "a row that isn't chosen is, already by the press"
    );
    let right = Rc::new(std::cell::Cell::new(0));
    let log = Rc::clone(&right);
    app.on_row_right_clicked(move |_| log.set(log.get() + 1));
    app.set_selected_count(2);
    right_click(window, 300.0, row_at(0));
    assert_eq!(right.get(), 1);
    save(window, "menu-row-multi.png", 1180, 760);
    press(window, Key::Escape);
    app.set_selected_count(0);
    right_click(window, 300.0, 470.0);
    save(window, "menu-empty.png", 1180, 760);
    press(window, Key::Escape);
    let undone = Rc::new(std::cell::Cell::new(false));
    let log = Rc::clone(&undone);
    app.on_snack_clicked(move || log.set(true));
    let texts = saganak_i18n::Texts::new(forced_language().as_deref().unwrap_or("tr"));
    app.set_snack_text(texts.get("snack_deleted", &[&3]).into());
    app.set_snack_action(texts.get("snack_undo", &[]).into());
    app.set_snack_shown(true);
    save(window, "snackbar.png", 1180, 760);
    focus_window(app);
    for _ in 0..3 {
        press(window, slint::platform::Key::Tab);
    }
    save(window, "focus-ring.png", 1180, 760);
    app.set_summary(SelectionSummary {
        count: 3,
        size: "1,2 GB / 3,4 GB".into(),
        progress: 0.35,
        active: 1,
        paused: 1,
        done: 1,
        failed: 0,
        deleted: false,
    });
    save(window, "detail-multi.png", 1180, 760);
    app.set_summary(SelectionSummary::default());
    click(window, 922.0, 460.0, 1);
    assert!(undone.get(), "the snackbar's Undo");
    undone.set(false);
    focus_window(app);
    press(window, slint::platform::Key::Backtab);
    press(window, slint::platform::Key::Return);
    assert!(undone.get(), "Undo is the last Tab stop");
    app.set_snack_shown(false);
    let rows = app.get_rows();
    if let Some(mut first) = rows.row_data(0) {
        first.focused = true;
        rows.set_row_data(0, first.clone());
        save(window, "list-focus.png", 1180, 760);
        first.focused = false;
        rows.set_row_data(0, first);
    }
}

/// The row menu opened and used without the mouse.
fn check_menu_keys(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let (rows, present) = (app.get_rows(), app.get_categories_present());
    let paused = item(41, "ubuntu.iso", Status::Paused, 4 << 30, 1 << 30);
    show(app, &[(paused, None)], comma(), tr_units());
    app.set_selected_count(0);
    app.set_focused_row(0);
    app.set_queue_names(ModelRc::new(VecModel::from(vec![SharedString::from("Gece")])));
    let queue = |id: &str, text: &str| crate::MenuEntry {
        id: id.into(),
        text: text.into(),
        ..crate::MenuEntry::default()
    };
    app.set_queue_entries(ModelRc::new(VecModel::from(vec![
        queue("queue:0", "Ana kuyruk"),
        queue("queue:1", "Gece"),
    ])));
    let picked = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&picked);
    app.on_row_menu(move |id, action| log.borrow_mut().push(format!("{id} {action}")));
    let steps = Rc::new(std::cell::Cell::new(0));
    let log = Rc::clone(&steps);
    app.on_list_step(move |_, _, _, _| log.set(log.get() + 1));
    let f10 = SharedString::from(Key::F10);
    app.invoke_restore_focus();
    chord(window, &[Key::Shift], &f10);
    save(window, "menu-keys.png", 1180, 760);
    press(window, Key::DownArrow);
    press(window, Key::Return);
    assert_eq!(*picked.borrow(), ["41 restart"], "Pause isn't there");
    press(window, Key::Menu);
    press(window, Key::End);
    press(window, Key::UpArrow);
    press(window, Key::UpArrow);
    press(window, Key::RightArrow);
    press(window, Key::DownArrow);
    save(window, "menu-keys-sub.png", 1180, 760);
    press(window, Key::LeftArrow);
    press(window, Key::RightArrow);
    press(window, Key::DownArrow);
    press(window, Key::Return);
    assert_eq!(*picked.borrow(), ["41 restart", "41 queue:1"]);
    assert_eq!(steps.get(), 0, "the list stays where it is under the menu");
    press(window, Key::Menu);
    press(window, Key::Escape);
    press(window, Key::DownArrow);
    assert_eq!(steps.get(), 1, "the focus is back in the list");
    press(window, Key::Menu);
    press(window, Key::DownArrow);
    press(window, Key::DownArrow);
    press(window, Key::RightArrow);
    press(window, Key::DownArrow);
    save(window, "menu-download.png", 1180, 760);
    press(window, Key::Return);
    assert_eq!(picked.borrow().last().unwrap(), "41 limits");
    app.on_row_menu(|_, _| {});
    app.set_queue_names(ModelRc::default());
    app.set_queue_entries(ModelRc::default());
    app.set_focused_row(-1);
    app.set_rows(rows);
    app.set_categories_present(present);
}

/// The menu of several rows offers what one of them can do, and closes with the focus of the window.
fn check_multi_menu(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let one = item(51, "ubuntu.iso", Status::Downloading, 4 << 30, 1 << 30);
    let two = item(52, "report.pdf", Status::Completed, 3 << 20, 3 << 20);
    show(app, &[(one, None), (two, None)], comma(), tr_units());
    app.set_selected_count(2);
    app.set_focused_row(0);
    app.set_selection_can_resume(false);
    app.set_selection_can_pause(true);
    let picked = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&picked);
    app.on_selection_action(move |action| log.borrow_mut().push(action.into()));
    let steps = Rc::new(std::cell::Cell::new(0));
    let log = Rc::clone(&steps);
    app.on_list_step(move |_, _, _, _| log.set(log.get() + 1));
    app.invoke_restore_focus();
    press(window, Key::Menu);
    press(window, Key::Return);
    assert_eq!(*picked.borrow(), ["pause"], "Resume isn't there");
    press(window, Key::Menu);
    press(window, Key::DownArrow);
    assert_eq!(steps.get(), 0, "the menu has the arrows");
    let keys = app.global::<crate::MenuKeys>();
    keys.set_left(keys.get_left() + 1);
    settle(window, 50);
    press(window, Key::DownArrow);
    assert_eq!(steps.get(), 1, "the menu is closed");
}

fn render_schedule(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let today = jiff::civil::date(2027, 1, 13);
    let cells: Vec<DayCell> = crate::calendar::grid_within(today.first_of_month(), Some(today), None)
        .iter()
        .map(|c| DayCell {
            day: i32::from(c.day),
            in_month: c.in_month,
            enabled: c.enabled,
            selected: c.date == jiff::civil::date(2027, 1, 20),
            band_left: false,
            band_right: false,
            today: c.date == today,
        })
        .collect();
    let (add_surface, add) = open_add(ThemeMode::Light);
    let a = add.global::<AddState>();
    a.set_schedule_date("20.01.2027".into());
    a.set_schedule_time("23:00".into());
    a.set_schedule_month_title("Ocak 2027".into());
    a.set_schedule_weekdays(ModelRc::new(VecModel::from(
        ["Pt", "Sa", "Ça", "Pe", "Cu", "Ct", "Pz"]
            .map(SharedString::from)
            .to_vec(),
    )));
    a.set_schedule_cells(ModelRc::new(VecModel::from(cells)));
    a.set_scheduling(true);
    save(&add_surface, "schedule.png", 640, 500);
    save(&add_surface, "schedule-small.png", 520, 420);
    a.set_scheduling(false);
    add.set_drop_hover(true);
    save(&add_surface, "add-drop.png", 640, 500);
    app.set_drop_hover(true);
    save(window, "drop-overlay.png", 1180, 760);
    app.set_drop_hover(false);
}

/// The details under the list at every size, dragged to another height and closed.
fn check_layouts(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let line = app.global::<crate::Theme>().get_outline_variant();
    let top = |pixels: &[Rgb8Pixel], width: usize| {
        let same = |p: &&Rgb8Pixel| p.r == line.red() && p.g == line.green() && p.b == line.blue();
        pixels
            .chunks(width)
            .skip(100)
            .position(|row| row.iter().filter(same).count() > width - 230)
            .unwrap()
            + 100
    };
    assert_eq!(top(&save(window, "layout-wide.png", 1920, 1080), 1920), 1080 - 26 - 236);
    check_splitter(app, window);
    app.set_details_height(200.0);
    assert_eq!(top(&save(window, "layout-split.png", 1180, 760), 1180), 760 - 26 - 200);
    app.set_details_height(236.0);
    app.set_details_open(false);
    save(window, "layout-no-details.png", 1180, 760);
    app.invoke_open_details(-1);
    assert!(app.get_details_open());
    check_detail_tabs(app, window);
    let mut compact = Settings {
        density: ListDensity::Compact,
        ..desktop(ThemeMode::Dark)
    };
    dress(app, &compact);
    save(window, "layout-compact.png", 1180, 760);
    (compact.sort_order, compact.sort_reversed) = (SortOrder::Name, true);
    dress(app, &compact);
    app.set_status_active("3 etkin".into());
    save(window, "list-table.png", 1500, 760);
    app.set_queue_names(ModelRc::new(VecModel::from(vec![SharedString::from("Gece")])));
    app.set_queue_filter(1);
    save(window, "list-sidebar.png", 1500, 760);
    check_offer_cards(app, window);
    check_queue_drag(app, window);
    app.set_queue_filter(-1);
    app.set_queue_names(ModelRc::default());
    dress(app, &desktop(ThemeMode::Dark));
    check_bars(app, window);
    save(window, "layout-narrow.png", 900, 760);
    check_filter_menu(app, window);
    assert_eq!(top(&save(window, "layout-small.png", 720, 480), 720), 480 - 26 - 222);
    window.set_size(slint::PhysicalSize::new(1180, 760));
}

/// The menus of the command bar and the status bar.
fn check_bars(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    window.set_size(slint::PhysicalSize::new(1180, 760));
    settle(window, 50);
    let log = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&log);
    app.on_more_action(move |a| seen.borrow_mut().push(a.into()));
    let seen = Rc::clone(&log);
    app.on_set_limit(move |kb| seen.borrow_mut().push(format!("limit {kb}")));
    click(window, 1158.0, 22.0, 1);
    press(window, Key::End);
    press(window, Key::RightArrow);
    press(window, Key::DownArrow);
    save(window, "menu-more.png", 1180, 760);
    press(window, Key::Return);
    focus_window(app);
    // The status bar comes last: Shift+Tab goes back to its limit.
    press(window, Key::Backtab);
    press(window, Key::Space);
    for _ in 0..3 {
        press(window, Key::DownArrow);
    }
    save(window, "menu-limit.png", 1180, 760);
    press(window, Key::Return);
    assert_eq!(*log.borrow(), ["done-1", "limit 2048"]);
    app.invoke_focus_search();
    press(window, Key::Backtab);
    press(window, Key::Space);
    save(window, "menu-add.png", 1180, 760);
    press(window, Key::Escape);
}

/// The narrow sidebar keeps the filters by category, queue and torrent in a menu.
fn check_filter_menu(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    crate::app::sidebar::paint_filter_menu(app);
    let picked = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&picked);
    app.on_filter_picked(move |id| seen.borrow_mut().push(id.into()));
    let deleted = if app.get_show_deleted() { 36.0 } else { 0.0 };
    click(window, 24.0, 4.0 + 5.0 * 36.0 + deleted + 18.0, 1);
    press(window, Key::DownArrow);
    press(window, Key::DownArrow);
    save(window, "menu-filters.png", 900, 760);
    press(window, Key::Return);
    let first = app.get_categories_present().row_data(0).unwrap();
    assert_eq!(*picked.borrow(), [format!("category:{first}")]);
}

/// The tabs of the details by the keyboard, the button that moves the panel and the one that closes it.
fn check_detail_tabs(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let state = app.global::<DetailState>();
    let steps = Rc::new(std::cell::Cell::new(0));
    let log = Rc::clone(&steps);
    app.on_list_step(move |_, _, _, _| log.set(log.get() + 1));
    let was = (app.get_selected_id(), state.get_found());
    state.set_found(true);
    state.set_tab(0);
    app.set_details_open(false);
    window.set_size(slint::PhysicalSize::new(1180, 760));
    settle(window, 50);
    state.set_focus_wanted(true);
    app.invoke_open_details(1);
    settle(window, 50);
    save(window, "focus-detail-tab.png", 1180, 760);
    press(window, Key::RightArrow);
    assert_eq!(state.get_tab(), 1);
    press(window, Key::LeftArrow);
    press(window, Key::LeftArrow);
    assert_eq!(state.get_tab(), 4, "round to the last one");
    state.set_tab(0);
    press(window, Key::Escape);
    press(window, Key::DownArrow);
    assert_eq!(steps.get(), 1, "Escape goes back to the list");
    app.set_details_right(true);
    save(window, "layout-right.png", 1500, 760);
    save(window, "layout-right-small.png", 990, 760);
    app.set_details_width(320.0);
    save(window, "layout-right-narrow.png", 1000, 760);
    app.set_details_width(420.0);
    app.set_details_right(false);
    app.set_selected_id(was.0);
    state.set_found(was.1);
}

fn check_splitter(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let kept = Rc::new(std::cell::Cell::new(0));
    let seen = Rc::clone(&kept);
    app.on_layout_changed(move || seen.set(seen.get() + 1));
    window.set_size(slint::PhysicalSize::new(1180, 760));
    settle(window, 50);
    let at = |y: f32| slint::LogicalPosition::new(700.0, y);
    window.dispatch_event(WindowEvent::PointerMoved { position: at(498.0) });
    window.dispatch_event(WindowEvent::PointerPressed {
        position: at(498.0),
        button: PointerEventButton::Left,
    });
    for y in [474.0, 454.0, 438.0] {
        window.dispatch_event(WindowEvent::PointerMoved { position: at(y) });
        settle(window, 20);
    }
    window.dispatch_event(WindowEvent::PointerReleased {
        position: at(438.0),
        button: PointerEventButton::Left,
    });
    settle(window, 600);
    assert!(
        (app.get_details_height() - 296.0).abs() < 1.0,
        "{}",
        app.get_details_height()
    );
    assert_eq!(kept.get(), 1, "the height is kept once the mouse lets go");
    click(window, 700.0, 438.0, 2);
    click(window, 700.0, 438.0, 2);
    settle(window, 600);
    assert!(
        (app.get_details_height() - 236.0).abs() < 1.0,
        "a double click puts it back"
    );
    app.on_layout_changed(|| {});
}

/// The offers are thin bars over the whole list, above its titles.
fn check_offer_cards(app: &AppWindow, window: &MinimalSoftwareWindow) {
    app.set_clipboard_url("https://example.com/files/archive.zip".into());
    let link = save(window, "list-clipboard.png", 1500, 760);
    app.set_clipboard_url(SharedString::new());
    app.global::<crate::RequestsState>().set_count(3);
    let requests = save(window, "list-requests.png", 1500, 760);
    let opened = Rc::new(std::cell::RefCell::new(String::new()));
    let log = Rc::clone(&opened);
    app.on_window_key(move |k| *log.borrow_mut() = k.into());
    click(window, 900.0, BAR + 18.0, 1);
    assert_eq!(
        *opened.borrow(),
        "show-requests",
        "a click on the bar opens the requests"
    );
    app.global::<crate::RequestsState>().set_count(0);
    leave(window);
    let update = app.global::<crate::UpdateState>();
    update.set_version("0.5.1".into());
    let offered = save(window, "list-update.png", 1500, 760);
    let failed = pick(
        "Güncelleme indirilemedi: İndirilen dosya bozuk; yeniden deneyin",
        "Could not download the update: The downloaded file is damaged; try again",
    );
    update.set_error(failed.into());
    let error = save(window, "list-update-error.png", 1500, 760);
    update.set_error(SharedString::new());
    update.set_by_hand(true);
    let by_hand = save(window, "list-update-by-hand.png", 1500, 760);
    let hand = offer_buttons(app, window, 1500.0);
    update.set_by_hand(false);
    update.set_version("1a2b3c4".into());
    update.set_is_build(true);
    update.set_changes(14);
    save(window, "list-build-narrow.png", 720, 760);
    let narrow = offer_buttons(app, window, 720.0);
    let build = save(window, "list-build.png", 1500, 760);
    let wide = offer_buttons(app, window, 1500.0);
    update.set_is_build(false);
    update.set_changes(-1);
    update.set_version(SharedString::new());
    let both = ["accept", "later"];
    assert_eq!([hand, narrow, wide], [both; 3], "the buttons from right to left");
    let bar = app.global::<crate::Theme>().get_surface_container();
    for pixels in [link, requests, offered, error, by_hand, build] {
        check_offer_bar(&pixels, bar);
    }
    check_update_bar(app, window);
}

/// A click beside the buttons of the update's bar opens the notes, also while it downloads.
fn check_update_bar(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let update = app.global::<crate::UpdateState>();
    let calls = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    update.on_open(move || log.borrow_mut().push("open"));
    let log = Rc::clone(&calls);
    update.on_install(move || log.borrow_mut().push("install"));
    update.set_version("0.5.1".into());
    settle(window, 50);
    click(window, 900.0, BAR + 18.0, 1);
    assert_eq!(*calls.borrow(), ["open"]);
    update.set_progress(0.4);
    settle(window, 50);
    click(window, 900.0, BAR + 18.0, 1);
    assert_eq!(*calls.borrow(), ["open", "open"]);
    update.on_open(|| {});
    update.on_install(|| {});
    update.set_progress(-1.0);
    update.set_version(SharedString::new());
    leave(window);
}

/// What the buttons of the update's bar do, from right to left, in a window this wide.
fn offer_buttons(app: &AppWindow, window: &MinimalSoftwareWindow, width: f32) -> Vec<&'static str> {
    let update = app.global::<crate::UpdateState>();
    let calls = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    update.on_install(move || log.borrow_mut().push("accept"));
    let log = Rc::clone(&calls);
    update.on_later(move || log.borrow_mut().push("later"));
    for step in 0..32_u8 {
        click(window, width - 20.0 - 12.0 * f32::from(step), BAR + 18.0, 2);
    }
    update.on_install(|| {});
    update.on_later(|| {});
    leave(window);
    let mut seen = calls.take();
    seen.dedup();
    seen
}

fn check_offer_bar(pixels: &[Rgb8Pixel], bar: slint::Color) {
    let same = |p: &Rgb8Pixel| p.r == bar.red() && p.g == bar.green() && p.b == bar.blue();
    let from = 208;
    assert_eq!(
        column_run(pixels, 1500, from + 2, bar),
        35,
        "a bar of 36 px with a line under it"
    );
    let column = pixels.iter().skip(from as usize + 2).step_by(1500);
    let top = column.clone().position(same).unwrap();
    let row = &pixels[(top + 1) * 1500..(top + 2) * 1500];
    assert_eq!(
        (row.iter().position(same), row.iter().rposition(same)),
        (Some(208), Some(1499)),
        "the list's width"
    );
}

/// A click on a title sorts, the line after it changes the width, a right click opens the menu of the columns.
fn check_table_header(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    let log = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&log);
    app.on_sort_header(move |kind| seen.borrow_mut().push(format!("sort {kind}")));
    let seen = Rc::clone(&log);
    app.on_column_resized(move |kind, width, name| seen.borrow_mut().push(format!("{kind}: {width} {name}")));
    let seen = Rc::clone(&log);
    app.on_columns_changed(move || seen.borrow_mut().push("keep".into()));
    let seen = Rc::clone(&log);
    app.on_reset_column(move |kind| seen.borrow_mut().push(format!("reset {kind}")));
    let seen = Rc::clone(&log);
    app.on_column_picked(move |id| seen.borrow_mut().push(id.into()));
    window.set_size(slint::PhysicalSize::new(1180, 760));
    settle(window, 50);
    let y = row_at(0) - 30.0;
    let table = app.global::<crate::Table>();
    let last = table.get_columns().iter().last().unwrap();
    // The name takes what the others leave of the list, and the size's 80 px follow it.
    let name = 1180.0 - 208.0 - 2.0 * 8.0 - last.x - last.width;
    let size = 208.0 + 8.0 + name;
    click(window, size + 40.0, y, 1);
    let edge = size + 80.0 + 140.0;
    let at = |x: f32| slint::LogicalPosition::new(x, y);
    window.dispatch_event(WindowEvent::PointerMoved { position: at(edge) });
    window.dispatch_event(WindowEvent::PointerPressed {
        position: at(edge),
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerMoved {
        position: at(edge + 30.0),
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position: at(edge + 30.0),
        button: PointerEventButton::Left,
    });
    settle(window, 600);
    assert_eq!(
        *log.borrow(),
        ["sort 1".to_owned(), format!("2: 170 {name}"), "keep".to_owned()]
    );
    log.borrow_mut().clear();
    let seen = Rc::clone(&log);
    app.on_column_carried(move |kind, x, done| seen.borrow_mut().push(format!("carry {kind} {x:.0} {done}")));
    window.dispatch_event(WindowEvent::PointerMoved {
        position: at(size + 40.0),
    });
    window.dispatch_event(WindowEvent::PointerPressed {
        position: at(size + 40.0),
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerMoved {
        position: at(size + 160.0),
    });
    table.set_drop_at(220.0);
    save(window, "column-moving.png", 1180, 760);
    table.set_drop_at(-1.0);
    window.dispatch_event(WindowEvent::PointerReleased {
        position: at(size + 160.0),
        button: PointerEventButton::Left,
    });
    settle(window, 600);
    assert_eq!(
        *log.borrow(),
        ["carry 1 160 false", "carry 1 160 true"],
        "a carried title doesn't sort"
    );
    log.borrow_mut().clear();
    click(window, size, y, 2);
    click(window, size, y, 2);
    assert!(log.borrow().contains(&"reset 0".to_owned()), "{:?}", log.borrow());
    settle(window, 600);
    log.borrow_mut().clear();
    right_click(window, size + 40.0, y);
    save(window, "menu-columns.png", 1180, 760);
    press(window, Key::DownArrow);
    press(window, Key::Return);
    assert_eq!(*log.borrow(), ["SIZE"]);
    #[cfg(feature = "torrent")]
    {
        right_click(window, size + 40.0, y);
        press(window, Key::End);
        press(window, Key::UpArrow);
        press(window, Key::RightArrow);
        save(window, "menu-columns-more.png", 1180, 760);
        press(window, Key::Return);
        assert_eq!(*log.borrow(), ["SIZE", "PEERS"]);
    }
}

/// A name that was given a width makes way for the other columns in a narrow window.
fn check_name_width(app: &AppWindow) {
    let table = app.global::<crate::Table>();
    let before = table.get_columns();
    let mut columns: Vec<_> = before.iter().collect();
    columns[0].width = 700.0;
    table.set_columns(ModelRc::new(VecModel::from(columns)));
    let others = table.get_rest() + 2.0 * table.get_edge() + table.get_end_room();
    let widths = [900.0, 500.0, 100.0].map(|left| format!("{:.0}", table.invoke_name_width(others + left)));
    assert_eq!(widths, ["700", "500", "240"]);
    table.set_held_name(700.0);
    let held = table.invoke_name_width(others + 500.0);
    assert_eq!(format!("{held:.0}"), "700", "while a line is held");
    table.set_held_name(0.0);
    table.set_columns(before);
}

/// The last of ten thousand rows is a jump away.
fn check_long_list(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let (rows, present) = (app.get_rows(), app.get_categories_present());
    let all: Vec<_> = (0..10_000)
        .map(|i| {
            (
                item(i, &format!("file {i}.zip"), Status::Completed, 1 << 20, 1 << 20),
                None,
            )
        })
        .collect();
    show(app, &all, comma(), tr_units());
    let model = app.get_rows();
    let mut last = model.row_data(9_999).unwrap();
    last.selected = true;
    model.set_row_data(9_999, last);
    app.invoke_ensure_row_visible(9_999);
    let pixels = save(window, "list-long.png", 1180, 760);
    let chosen = app.global::<crate::Theme>().get_secondary_container();
    assert!(
        column_run(&pixels, 1180, 214, chosen) >= 24,
        "the last row is on screen"
    );
    app.invoke_ensure_row_visible(0);
    app.set_rows(rows);
    app.set_categories_present(present);
}

/// Dragging a row onto a queue in the sidebar moves it there.
fn check_queue_drag(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let moved = Rc::new(std::cell::Cell::new(-2));
    let seen = Rc::clone(&moved);
    app.on_move_to_queue(move |q| seen.set(q));
    let chosen = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&chosen);
    app.on_row_clicked(move |_, _, _| count.set(count.get() + 1));
    app.set_drag_data(slint::DataTransfer::from(SharedString::from("saganak-downloads")));
    let at = |x: f32, y: f32| {
        window.dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x, y),
        });
        settle(window, 20);
    };
    let row = 79.0;
    at(600.0, row);
    window.dispatch_event(WindowEvent::PointerPressed {
        position: slint::LogicalPosition::new(600.0, row),
        button: PointerEventButton::Left,
    });
    settle(window, 150);
    assert_eq!(chosen.get(), 1, "a row is chosen before it is dragged");
    for x in [580.0, 500.0, 400.0, 300.0, 200.0] {
        at(x, row);
    }
    // Below the states, the categories and the main queue, each group under its title.
    let categories = u8::try_from(app.get_categories_present().row_count()).unwrap();
    let queue = 283.0 + 26.0 * f32::from(categories);
    for y in [200.0, 300.0, queue] {
        at(190.0, y);
    }
    window.dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(190.0, queue),
        button: PointerEventButton::Left,
    });
    settle(window, 100);
    assert_eq!(moved.get(), 1, "the row dropped on the named queue");
    app.on_row_clicked(|_, _, _| {});
}

/// The bar above the list in the Normal density.
const BAR: f32 = 44.0;

/// The middle of a row, below the bar and the header.
pub(super) fn row_at(i: u8) -> f32 {
    BAR + 28.0 + 32.0 * f32::from(i) + 16.0
}

fn right_click(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Right,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Right,
    });
    settle(window, 100);
}

/// A left click; the second of two quick clicks at the same place counts as a double click.
pub(super) fn click(window: &MinimalSoftwareWindow, x: f32, y: f32, nth: u32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    settle(window, if nth == 1 { 600 } else { 10 });
}

/// Takes the mouse off the window, so nothing under it stays tinted.
fn leave(window: &MinimalSoftwareWindow) {
    window.dispatch_event(slint::platform::WindowEvent::PointerExited);
    settle(window, 200);
}

fn hover(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    window.dispatch_event(slint::platform::WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(x, y),
    });
    settle(window, 1200);
}

/// Resting the mouse on an icon button names what it does.
fn check_tooltip(app: &AppWindow, window: &MinimalSoftwareWindow) {
    app.set_selected_id(-1);
    window.set_size(slint::PhysicalSize::new(1180, 760));
    settle(window, 100);
    hover(window, 1158.0, BAR / 2.0);
    save(window, "tooltip-icon.png", 1180, 760);
    hover(window, 1000.0, 600.0);
}

/// Escape cancels a dialog and Enter confirms it.
fn check_dialog_keys(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let confirmed = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&confirmed);
    app.on_delete_confirmed(move |_| count.set(count.get() + 1));
    let dismissed = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&dismissed);
    app.on_dialog_dismissed(move || count.set(count.get() + 1));
    app.set_delete_count(1);
    settle(window, 50);
    press(window, Key::Escape);
    assert_eq!(app.get_delete_count(), 0);
    assert_eq!((confirmed.get(), dismissed.get()), (0, 1));
    app.set_delete_count(1);
    settle(window, 50);
    press(window, Key::Return);
    assert_eq!(app.get_delete_count(), 0);
    assert_eq!(confirmed.get(), 1);

    let modes = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = Rc::clone(&modes);
    app.on_delete_confirmed(move |mode| log.borrow_mut().push(mode));
    app.invoke_open_delete(1, 0);
    settle(window, 50);
    press(window, Key::DownArrow);
    press(window, Key::Return);
    assert_eq!(*modes.borrow(), [1], "the arrows choose what is deleted, Enter answers");
}

/// The add window's keys: in the links field only Ctrl+Enter downloads, and Escape closes the window.
fn check_add_keys() {
    use slint::platform::Key;
    let (window, w) = open_add(ThemeMode::Dark);
    let window = &window;
    let add = w.global::<AddState>();
    let submitted = Rc::new(std::cell::Cell::new(0));
    let cancelled = Rc::new(std::cell::Cell::new(0));
    let s = Rc::clone(&submitted);
    add.on_submit(move || s.set(s.get() + 1));
    let c = Rc::clone(&cancelled);
    w.on_cancelled(move || c.set(c.get() + 1));
    add.set_link_count(1);
    add.set_probe_state(0);
    add.set_video_link(false);
    settle(window, 100);
    press(window, Key::Return);
    assert_eq!(submitted.get(), 0, "plain Enter in the links field");
    chord(window, &[Key::Control], &slint::SharedString::from(Key::Return));
    assert_eq!(submitted.get(), 1);
    let formats: Vec<SharedString> = ["Kaynak gibi".into(), "MP4".into()].into();
    let before = add.get_formats();
    add.set_formats(ModelRc::new(VecModel::from(formats)));
    add.set_clip_on(true);
    add.set_clip_error(true);
    settle(window, 50);
    chord(window, &[Key::Control], &slint::SharedString::from(Key::Return));
    assert_eq!(submitted.get(), 1, "a part with wrong times");
    add.set_clip_error(false);
    settle(window, 50);
    chord(window, &[Key::Control], &slint::SharedString::from(Key::Return));
    assert_eq!(submitted.get(), 2, "a part with right times");
    add.set_clip_on(false);
    add.set_formats(before);
    let nothing_to_add = [(true, 2, false), (false, 7, true)];
    for (video, probe, none_chosen) in nothing_to_add {
        add.set_video_link(video);
        add.set_probe_state(probe);
        add.set_list_none_chosen(none_chosen);
        settle(window, 50);
        chord(window, &[Key::Control], &slint::SharedString::from(Key::Return));
        assert_eq!(submitted.get(), 2, "nothing to add in state {probe}");
    }
    add.set_video_link(false);
    add.set_list_none_chosen(false);
    check_footer();
    check_number_field(&add, window);
    check_dropdown_keys(&add, window, &cancelled);
    check_ticks(&add, window);
    check_list_picker_keys(&add, window);
    cancelled.set(0);
    press(window, Key::Escape);
    assert_eq!(cancelled.get(), 1, "Escape on a ticked row");
    add.set_probe_state(0);
    add.set_waiting(2);
    save(window, "add-waiting.png", 640, 500);
    add.set_waiting(0);
}

/// Presses Tab until `key` does something, which is when `there` says so.
fn tab_until(window: &MinimalSoftwareWindow, key: slint::platform::Key, there: impl Fn() -> bool) {
    for _ in 0..40 {
        press(window, slint::platform::Key::Tab);
        press(window, key);
        if there() {
            return;
        }
    }
    panic!("no Tab stop answers the key");
}

/// The last buttons of the form: from its first field they are the nearest ones backwards.
fn check_footer() {
    use slint::platform::Key;
    let (surface, add) = open_add(ThemeMode::Dark);
    let a = add.global::<AddState>();
    a.set_link_count(1);
    let sent = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (log, weak) = (Rc::clone(&sent), add.as_weak());
    a.on_submit(move || {
        let w = weak.unwrap();
        log.borrow_mut().push(w.global::<AddState>().get_start_paused());
    });
    settle(&surface, 50);
    for _ in 0..2 {
        press(&surface, Key::Backtab);
    }
    press(&surface, Key::Return);
    press(&surface, Key::Backtab);
    press(&surface, Key::Return);
    chord(&surface, &[Key::Control], &SharedString::from(Key::Return));
    assert_eq!(
        *sent.borrow(),
        [true, false, false],
        "Add to queue, Download, Ctrl+Enter"
    );
}

/// The number of connections: the arrows step, a typed number counts at once and is brought back to its limits.
fn check_number_field(add: &AddState<'_>, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    add.set_probe_state(3);
    add.set_connections(8);
    settle(window, 50);
    tab_until(window, Key::UpArrow, || add.get_connections() == 9);
    press(window, Key::DownArrow);
    assert_eq!(add.get_connections(), 8);
    press(window, Key::PageDown);
    assert_eq!(add.get_connections(), 1, "no lower than the least");
    chord(window, &[Key::Control], "a");
    chord(window, &[], "7");
    assert_eq!(add.get_connections(), 7, "counts while it is typed");
    chord(window, &[], "7");
    chord(window, &[], "7");
    press(window, Key::Return);
    assert_eq!(add.get_connections(), 32, "777 becomes the most there can be");
    chord(window, &[Key::Control], "a");
    press(window, Key::Delete);
    press(window, Key::Return);
    assert_eq!(add.get_connections(), 32, "an empty box keeps the number");
    add.set_connections(8);
    tab_until(window, Key::UpArrow, || add.get_speed_limit() == "100");
    chord(window, &[Key::Control], "a");
    chord(window, &[], "0");
    press(window, Key::Return);
    assert_eq!(add.get_speed_limit(), "", "0 is no limit");
    add.set_probe_state(0);
    settle(window, 50);
}

/// A list of ticks is one Tab stop: Space opens it and ticks, and Escape closes only the list.
fn check_dropdown_keys(add: &AddState<'_>, window: &MinimalSoftwareWindow, cancelled: &std::cell::Cell<i32>) {
    use slint::platform::Key;
    let picks: Vec<Pick> = ["English", "Deutsch", "Turkish"]
        .map(|t| Pick {
            text: t.into(),
            checked: false,
        })
        .to_vec();
    add.set_can_mux(true);
    add.set_subtitles(ModelRc::new(VecModel::from(picks)));
    add.set_probe_state(5);
    let log = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = Rc::clone(&log);
    add.on_toggle_subtitle(move |i, on| seen.borrow_mut().push((i, on)));
    settle(window, 50);
    for _ in 0..40 {
        press(window, Key::Tab);
        press(window, Key::DownArrow);
        press(window, Key::DownArrow);
        press(window, Key::Space);
        if !log.borrow().is_empty() {
            break;
        }
        press(window, Key::Escape);
    }
    assert_eq!(*log.borrow(), [(1, true)]);
    save(window, "add-ticks.png", 640, 736);
    press(window, Key::End);
    press(window, Key::Space);
    assert_eq!(log.borrow()[1..], [(2, true)]);
    cancelled.set(0);
    press(window, Key::Escape);
    assert_eq!(cancelled.get(), 0, "Escape closes only the list");
    press(window, Key::Escape);
    assert_eq!(cancelled.get(), 1, "the next one closes the window");
    add.set_subtitles(ModelRc::default());
    add.set_advanced(false);
    add.set_probe_state(0);
    settle(window, 50);
}

/// A list's row ticked with Space keeps the focus, and its box still follows the list afterwards.
fn check_ticks(add: &AddState<'_>, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let rows = |on: bool| -> Vec<TickRow> { (0..3).map(|i| tick_row(i, "Video", "1 dk", on && i == 0)).collect() };
    let model = ModelRc::new(VecModel::from(rows(false)));
    add.set_list_rows(model.clone());
    add.set_probe_state(7);
    window.set_size(slint::PhysicalSize::new(1180, 1600));
    let ticks = Rc::new(std::cell::RefCell::new(Vec::<bool>::new()));
    let log = Rc::clone(&ticks);
    add.on_list_toggle(move |_, on, _| {
        log.borrow_mut().push(on);
        crate::app::keep_rows(&model, rows(on), |_| {});
    });
    settle(window, 50);
    for _ in 0..40 {
        press(window, Key::Tab);
        press(window, Key::Space);
        if !ticks.borrow().is_empty() {
            break;
        }
    }
    let draw = || {
        settle(window, 400);
        render(window, 1180, 1600)
    };
    let ticked = draw();
    press(window, Key::Space);
    assert_eq!(*ticks.borrow(), [true, false], "the second Space reaches the same row");
    let clear = draw();
    assert!(clear != ticked, "the row is in view");
    press(window, Key::Space);
    assert!(draw() == ticked, "ticked again");
    crate::app::keep_rows(&add.get_list_rows(), rows(false), |_| {});
    assert!(draw() == clear, "the box follows the list");
}

/// The keys of a playlist's table, which is one Tab stop, and those that turn its pages.
fn check_list_picker_keys(add: &AddState<'_>, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let mut rows: Vec<TickRow> = (0..5).map(|i| tick_row(i, "Video", "1 dk", false)).collect();
    rows[3].available = false;
    add.set_list_rows(ModelRc::new(VecModel::from(rows)));
    let log = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&log);
    add.on_list_toggle(move |i, _, shift| seen.borrow_mut().push(format!("{i} {shift}")));
    let seen = Rc::clone(&log);
    add.on_list_all(move |on| seen.borrow_mut().push(format!("all {on}")));
    let seen = Rc::clone(&log);
    add.on_list_go(move |page| seen.borrow_mut().push(format!("page {page}")));
    settle(window, 50);
    press(window, Key::Home);
    press(window, Key::Space);
    press(window, Key::DownArrow);
    chord(window, &[Key::Shift], " ");
    press(window, Key::DownArrow);
    press(window, Key::DownArrow);
    press(window, Key::Space);
    press(window, Key::End);
    press(window, Key::Space);
    assert_eq!(
        *log.borrow(),
        ["0 false", "1 true", "4 false"],
        "the unavailable row can't be ticked"
    );
    log.borrow_mut().clear();
    chord(window, &[Key::Control], "a");
    chord(window, &[Key::Control], &SharedString::from(Key::PageDown));
    assert_eq!(*log.borrow(), ["all true", "page 1"]);
    add.on_list_all(|_| {});
    add.on_list_go(|_| {});
}

pub(super) fn press(window: &MinimalSoftwareWindow, key: slint::platform::Key) {
    let text: slint::SharedString = key.into();
    window.dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
    settle(window, 50);
}

/// Holds `mods` down while `text` is pressed, as a shortcut like Ctrl+A.
pub(super) fn chord(window: &MinimalSoftwareWindow, mods: &[slint::platform::Key], text: &str) {
    use slint::platform::WindowEvent;
    for m in mods {
        window.dispatch_event(WindowEvent::KeyPressed { text: (*m).into() });
    }
    window.dispatch_event(WindowEvent::KeyPressed { text: text.into() });
    window.dispatch_event(WindowEvent::KeyReleased { text: text.into() });
    for m in mods.iter().rev() {
        window.dispatch_event(WindowEvent::KeyReleased { text: (*m).into() });
    }
    settle(window, 50);
}

/// The window's shortcuts do what they should, and none does while a dialog is open.
fn check_root_keys(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let calls = Rc::new(std::cell::RefCell::new(Vec::<&str>::new()));
    let log = Rc::clone(&calls);
    app.on_select_all(move || log.borrow_mut().push("select-all"));
    let log = Rc::clone(&calls);
    app.on_add(move |_| log.borrow_mut().push("add"));
    let log = Rc::clone(&calls);
    app.on_selection_action(move |a| log.borrow_mut().push(if a == "delete" { "delete" } else { "other" }));
    let log = Rc::clone(&calls);
    app.on_list_key(move |a| log.borrow_mut().push(if a == "delete" { "delete" } else { "other" }));
    let log = Rc::clone(&calls);
    app.on_window_key(move |a| {
        log.borrow_mut().push(match a.as_str() {
            "zoom-in" => "zoom-in",
            "open-torrent" => "open-torrent",
            "show-stats" => "show-stats",
            "show-logs" => "show-logs",
            "show-requests" => "show-requests",
            _ => "window",
        });
    });
    let asked = Rc::new(std::cell::RefCell::new(Vec::<i32>::new()));
    let log = Rc::clone(&asked);
    app.on_settings_asked(move |c| log.borrow_mut().push(c));
    app.set_selected_count(1);
    settle(window, 50);
    app.invoke_restore_focus();
    chord(window, &[Key::Control], "a");
    press(window, Key::Delete);
    assert_eq!(*calls.borrow(), ["select-all", "delete"]);
    calls.borrow_mut().clear();
    app.set_delete_count(1);
    settle(window, 50);
    app.invoke_restore_focus();
    chord(window, &[Key::Control], "n");
    chord(window, &[Key::Control], "a");
    assert!(calls.borrow().is_empty(), "dialog: {:?}", calls.borrow());
    app.set_delete_count(0);
    settle(window, 50);
    app.invoke_restore_focus();
    for key in ["2", "3", "5"] {
        chord(window, &[Key::Control], key);
    }
    assert_eq!(*calls.borrow(), ["show-stats", "show-logs", "show-requests"]);
    calls.borrow_mut().clear();
    chord(window, &[Key::Control], ",");
    chord(window, &[Key::Control], "4");
    // The last entry of the sidebar, over the status bar.
    click(window, 100.0, 714.0, 1);
    assert_eq!(
        *asked.borrow(),
        [-1, -1, -1],
        "the settings open in their own window, where they were left"
    );
    app.invoke_restore_focus();
    chord(window, &[Key::Control], "=");
    chord(window, &[Key::Control], "o");
    assert_eq!(*calls.borrow(), ["zoom-in", "open-torrent"]);
    calls.borrow_mut().clear();
    settle(window, 50);
    app.invoke_restore_focus();
    let moves = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&moves);
    app.on_list_key(move |a| log.borrow_mut().push(a.into()));
    chord(window, &[Key::Alt], &slint::SharedString::from(Key::UpArrow));
    chord(window, &[Key::Alt], &slint::SharedString::from(Key::DownArrow));
    assert_eq!(*moves.borrow(), ["order-up", "order-down"]);
    let log = Rc::clone(&calls);
    app.on_list_key(move |a| log.borrow_mut().push(if a == "delete" { "delete" } else { "other" }));
    settle(window, 50);
    calls.borrow_mut().clear();
    app.set_selected_count(0);
    app.invoke_focus_search();
    settle(window, 50);
    press(window, Key::Escape);
    chord(window, &[Key::Control], "a");
    assert_eq!(*calls.borrow(), ["select-all"], "after closing the search");
    calls.borrow_mut().clear();
    app.set_selected_count(0);
    app.invoke_focus_search();
    settle(window, 50);
    app.set_delete_count(1);
    settle(window, 50);
    app.set_delete_count(0);
    settle(window, 50);
    chord(window, &[Key::Control], "a");
    assert_eq!(*calls.borrow(), ["select-all"], "after a dialog");
}

/// The Deleted filter with a finished record whose file was kept, one whose file went and an unfinished one.
fn render_deleted(app: &AppWindow, window: &MinimalSoftwareWindow, units: DurationUnits<'_>) {
    let (rows, present) = (app.get_rows(), app.get_categories_present());
    let gone = |id, name, status, total, file: bool| {
        let mut d = item(
            id,
            name,
            status,
            total,
            if status == Status::Completed { total } else { 0 },
        );
        d.deleted_at = Some(1_797_600_000_000 - id * 3_600_000);
        d.file_ref = file.then(|| format!("C:/Downloads/{name}"));
        (d, None)
    };
    show(
        app,
        &[
            gone(11, "ubuntu-26.04-desktop-amd64.iso", Status::Completed, 6 << 30, true),
            gone(12, "Lecture 12 - Graph theory.mp4", Status::Completed, 840 << 20, false),
            gone(13, "dataset-2026-q3.tar.zst", Status::Paused, 12 << 30, false),
        ],
        '.',
        units,
    );
    app.set_show_deleted(true);
    app.set_keep_deleted(true);
    app.set_deleted_count(3);
    app.set_status_filter(5);
    save(window, "list-deleted.png", 1180, 760);
    app.set_purge_count(2);
    save(window, "deleted-purge.png", 1180, 760);
    app.set_purge_count(0);
    app.set_empty_count(3);
    save(window, "deleted-empty.png", 1180, 760);
    app.set_empty_count(0);
    app.set_delete_keeps(true);
    app.invoke_open_delete(1, 0);
    save(window, "delete-keeps.png", 1180, 760);
    app.set_delete_count(0);
    app.set_delete_keeps(false);
    app.set_rows(ModelRc::new(VecModel::from(Vec::<crate::DownloadRow>::new())));
    app.set_deleted_count(0);
    save(window, "list-deleted-empty.png", 1180, 760);
    app.set_status_filter(0);
    save(window, "list-empty.png", 1180, 760);
    app.set_category_filter(0);
    save(window, "list-no-match.png", 1180, 760);
    app.set_category_filter(-1);
    app.set_rows(rows);
    app.set_categories_present(present);
    app.set_show_deleted(false);
}

/// The add window opened for a page, with qualities and the output section.
fn render_compact(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let all = |density| Settings {
        theme_mode: ThemeMode::Light,
        density,
        list_columns: ListColumn::ALL.to_vec(),
        ..Settings::default()
    };
    dress(app, &all(ListDensity::Compact));
    save(window, "list-compact.png", 1180, 760);
    save(window, "list-wide.png", 1920, 900);
    dress(app, &all(ListDensity::Comfortable));
    save(window, "list-roomy.png", 1180, 760);
    dress(app, &desktop(ThemeMode::Light));
    render_deleted(
        app,
        window,
        DurationUnits {
            day: "d",
            hour: "h",
            minute: "m",
            second: "s",
        },
    );
}

fn render_collector() {
    let (window, add) = open_add(ThemeMode::Dark);
    add.global::<AddState>().set_adding(false);
    let c = add.global::<crate::CollectorState>();
    c.set_open(true);
    c.set_page("https://example.com/downloads/".into());
    c.set_state(2);
    c.set_counts(ModelRc::new(VecModel::from(vec![5, 1, 0, 1, 2, 1, 0])));
    c.set_picked(2);
    c.set_note("5 bağlantı bulundu, 5 gösteriliyor, 2 seçili".into());
    let link = |name: &str, detail: &str, checked: bool| tick_row(0, name, detail, checked);
    c.set_links(ModelRc::new(VecModel::from(vec![
        link("setup v2.exe", "Installer (64-bit) · example.com", true),
        link("manual.pdf", "Manual · example.com", false),
        link("disk.iso", "ISO · mirror.example", true),
        link("trailer.mp4", "cdn.example.com", false),
        link("source.tar.gz", "example.com", false),
    ])));
    save(&window, "collector.png", 800, 800);
    save(&window, "collector-narrow.png", 520, 420);
    let ticks = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = Rc::clone(&ticks);
    c.on_toggle(move |_, on, shift| log.borrow_mut().push((on, shift)));
    tab_until(&window, slint::platform::Key::Space, || !ticks.borrow().is_empty());
    press(&window, slint::platform::Key::DownArrow);
    chord(&window, &[slint::platform::Key::Shift], " ");
    assert_eq!(*ticks.borrow(), [(false, false), (true, true)], "Shift ticks a range");
}

fn render_diagnose(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let d = app.global::<crate::DiagnoseState>();
    d.set_open(true);
    d.set_url("https://files.example.com/big/disk.iso".into());
    let step = |title: &str, detail: &str, ok: bool, time: &str| crate::DiagnoseStep {
        title: title.into(),
        detail: detail.into(),
        ok,
        time: time.into(),
    };
    d.set_steps(ModelRc::new(VecModel::from(vec![
        step("Ad bulundu", "93.184.216.34", true, "12 ms"),
        step("Sunucuya bağlanıldı", "93.184.216.34:443", true, "48 ms"),
        step("İstek başarısız oldu", "HTTP 403 Forbidden", false, "210 ms"),
    ])));
    d.set_advice_title("Sunucu erişimi reddetti".into());
    d.set_advice("Oturum açmanızı, sayfayı Referer olarak, çerezlerini ya da bir tarayıcı isteyebilir.".into());
    save(window, "diagnose.png", 900, 760);
    d.set_open(false);
}

fn fill_offer(e: &crate::ExtensionState<'_>) {
    let row = |name: &str, gecko, state, detail: &str, busy, error: &str, manual| crate::OfferRow {
        name: name.into(),
        initial: name[..1].into(),
        gecko,
        state,
        detail: detail.into(),
        busy,
        error: error.into(),
        manual,
    };
    e.set_rows(ModelRc::new(VecModel::from(vec![
        row("Chrome", false, 2, "", false, "", false),
        row("Edge", false, 2, "", true, "", false),
        row(
            "Brave",
            false,
            3,
            "Tarayıcı Sağanak'ın yardımcısına ulaşamıyor",
            false,
            "",
            false,
        ),
        row("Vivaldi", false, 2, "", false, "Eklenti alınamadı: HTTP 500", true),
        row("Firefox", true, 1, "0.3.0 → 0.3.1", false, "", false),
        row("Zen", true, 0, "Sürüm 0.3.1", false, "", false),
    ])));
}

fn render_extension_offer(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let e = app.global::<crate::ExtensionState>();
    fill_offer(&e);
    e.set_connected("Zen".into());
    e.set_page(0);
    e.set_open(true);
    save(window, "offer.png", 900, 900);
    e.set_steps_browser("Chrome".into());
    e.set_steps_address("chrome://extensions".into());
    e.set_steps_folder(r"C:\Users\User\AppData\Roaming\Saganak\extension\chromium".into());
    e.set_page(1);
    save(window, "offer-chromium.png", 900, 760);
    e.set_open(false);
    e.set_connected("".into());
}

fn render_page(a: &AddState<'_>, window: &MinimalSoftwareWindow) {
    let strings = |items: &[&str]| {
        ModelRc::new(VecModel::from(
            items.iter().map(|t| slint::SharedString::from(*t)).collect::<Vec<_>>(),
        ))
    };
    a.set_page("https://site.example/film/izle".into());
    a.set_search_note("Sayfada 2 bağlantı bulundu".into());
    a.set_page_links(strings(&[
        "http://127.0.0.1:8099/master.m3u8",
        "http://127.0.0.1:8099/trailer.mp4",
    ]));
    a.set_qualities(strings(&[
        "1080p · 4.2 Mbit/s",
        "720p · 2.8 Mbit/s",
        "360p · 956 kbit/s",
    ]));
    a.set_quality(1);
    a.set_formats(strings(&["Kaynak gibi", "MP4", "MKV", "MP3", "M4A", "OPUS", "FLAC"]));
    a.set_format(3);
    a.set_format_audio(true);
    a.set_format_lossy(true);
    a.set_format_cover(true);
    a.set_has_cover(true);
    a.set_bitrate(1);
    a.set_clip_on(true);
    a.set_clip_start("1:30".into());
    a.set_clip_end("3:10".into());
    a.set_clip_note(pick("Bölümün uzunluğu: 1:40", "Length of the part: 1:40").into());
    a.set_can_precise(true);
    save(window, "add-page.png", 640, 1500);
    a.set_probe_state(0);
    save(window, "add-page-output.png", 640, 1500);
    a.set_format(1);
    a.set_format_audio(false);
    a.set_format_lossy(false);
    a.set_clip_mode(1);
    save(window, "add-page-video.png", 640, 1500);
    a.set_probe_state(4);
    a.set_page(slint::SharedString::new());
    a.set_page_links(strings(&[]));
    a.set_qualities(strings(&[]));
    a.set_formats(strings(&[]));
    a.set_clip_on(false);
}

fn render_add(app: &AppWindow) {
    language("tr");
    dress(app, &desktop(ThemeMode::Dark));
    let (window, add) = open_add(ThemeMode::Dark);
    let window = &window;
    let a = add.global::<AddState>();
    a.set_text("http://127.0.0.1:8099/master.m3u8".into());
    a.set_link_count(1);
    a.set_probe_state(4);
    a.set_stream_size("1,91 MB".into());
    a.set_stream_resolution("640×360".into());
    a.set_stream_bitrate("800 Kbit/s".into());
    a.set_stream_duration(pick("20 sn", "20 s").into());
    a.set_stream_segments(5);
    a.set_stream_format("MP4".into());
    a.set_can_mux(true);
    let picks = |names: &[(&str, bool)]| {
        ModelRc::new(VecModel::from(
            names
                .iter()
                .map(|(t, c)| Pick {
                    text: (*t).into(),
                    checked: *c,
                })
                .collect::<Vec<_>>(),
        ))
    };
    a.set_audio(picks(&[("Turkish", true), ("Original", true)]));
    a.set_subtitles(picks(&[("Turkish", true), ("English", false)]));
    a.set_audio_summary("Turkish, Original".into());
    a.set_subtitle_summary("Turkish".into());
    a.set_file_name("master.mp4".into());
    a.set_connections(8);
    a.set_location(r"C:\Users\User\Downloads\Sağanak".into());
    let agents: Vec<slint::SharedString> = ["Windows (Chrome)".into(), "Özel".into()].into();
    a.set_agents(ModelRc::new(VecModel::from(agents)));
    save(window, "add-stream.png", 640, 800);

    render_page(&a, window);

    a.set_probe_state(3);
    a.set_resume(1);
    a.set_size("8,00 MB".into());
    a.set_mime("application/octet-stream".into());
    a.set_single_reason(1);
    a.set_file_name("file.bin".into());
    a.set_advanced(true);
    a.set_has_public(true);
    a.set_has_metered(true);
    save(window, "add-file.png", 640, 1400);
    a.set_advanced(false);
    a.set_file_name("pack.zip".into());
    a.set_single_reason(0);
    a.set_resume(0);
    a.set_zip_available(true);
    a.set_zip_state(2);
    a.set_zip_note("3 dosyadan 2 tanesi seçili (420 KB); bunlar arşivin adındaki klasöre açılır.".into());
    a.set_zip_entries(ModelRc::new(VecModel::from(vec![
        tick_row(0, "readme.txt", "14,6 KB", true),
        tick_row(1, "data/big.bin", "400 KB", true),
        tick_row(2, "data/skip.bin", "300 KB", false),
    ])));
    save(window, "add-zip.png", 640, 700);
    a.set_zip_available(false);
    a.set_advanced(true);
    a.set_refresh_name("ubuntu-26.04-desktop-amd64.iso".into());
    save(window, "add-refresh.png", 640, 900);
    a.set_refresh_name(slint::SharedString::new());

    let long = format!(
        "https://four.pichive.online/nm.php?v={}&p=7vz",
        "ZpjATdFuRHcb-Mqqe3B-m-WN6z8LkHC50kQYYZDSuT0cwRsmA5".repeat(12)
    );
    a.set_advanced(false);
    a.set_text(long.as_str().into());
    a.set_probe_state(2);
    a.set_probe_error_kind(5);
    a.set_probe_error(
        saganak_service::mask(&format!(
            "error sending request for url ({long}): client error (Connect): dns error: Bilinen böyle bir ana bilgisayar yok. (os error 11001)"
        ))
        .into(),
    );
    save(window, "add-error-small.png", 640, 500);
    render_video(&a, window);
}

fn render_video(a: &AddState<'_>, window: &MinimalSoftwareWindow) {
    let picks = |names: &[(&str, bool)]| {
        ModelRc::new(VecModel::from(
            names
                .iter()
                .map(|(t, c)| Pick {
                    text: (*t).into(),
                    checked: *c,
                })
                .collect::<Vec<_>>(),
        ))
    };
    a.set_text("https://www.youtube.com/watch?v=jNQXAC9IVRw".into());
    a.set_probe_state(5);
    a.set_video_title("Me at the zoo".into());
    a.set_video_channel("jawed".into());
    a.set_video_site("YouTube".into());
    a.set_video_duration(pick("19 sn", "19 s").into());
    a.set_video_chapters(3);
    a.set_video_separate(true);
    a.set_can_mux(true);
    let qualities: Vec<slint::SharedString> = [
        pick(
            "Önerilen · 1080p60 · VP9 · Opus 160 kbps · 245 MB",
            "Recommended · 1080p60 · VP9 · Opus 160 kbps · 245 MB",
        )
        .into(),
        "En uyumlu · 1080p60 · H.264 · AAC 130 kbps · 260 MB".into(),
        "720p60 · VP9 · Opus 160 kbps · 140 MB".into(),
        pick(
            "Yalnız ses · Opus 160 kbps · 12,1 MB",
            "Sound only · Opus 160 kbps · 12.1 MB",
        )
        .into(),
    ]
    .into();
    a.set_video_qualities(ModelRc::new(VecModel::from(qualities)));
    a.set_video_quality(0);
    a.set_subtitles(picks(&[
        ("English", true),
        ("Deutsch", false),
        (pick("Türkçe (otomatik)", "Turkish (automatic)"), false),
    ]));
    a.set_file_name("Me at the zoo.mp4".into());
    save(window, "add-video.png", 640, 736);
    save(window, "add-video-small.png", 520, 420);
    a.set_probe_state(6);
    a.set_helper_busy(true);
    a.set_helper_progress("7,2 MB / 18,1 MB".into());
    save(window, "add-video-helper.png", 640, 760);
    render_add_list(a, window);
    a.set_helper_busy(false);
    a.set_helper_progress(slint::SharedString::new());
}

fn render_add_list(a: &AddState<'_>, window: &MinimalSoftwareWindow) {
    a.set_text("https://www.youtube.com/@YouTube/videos".into());
    a.set_probe_state(7);
    a.set_list_title("YouTube - Videos".into());
    a.set_list_info(pick("YouTube · 1000 video", "YouTube · 1,000 videos").into());
    let qualities: Vec<slint::SharedString> = [
        pick("En iyi", "Best").into(),
        "1080p".into(),
        pick("Yalnız ses", "Sound only").into(),
    ]
    .into();
    a.set_list_qualities(ModelRc::new(VecModel::from(qualities)));
    let titles = [
        "We asked Lilly Singh 42 personal questions",
        "Every creator in YouTube's GTAVI Livestream!",
        "GTAVI Livestream finale in Miami",
        "YouTube Recap 2026",
        "[Private video]",
        "A very long title that goes on and on to show how the row cuts it off at the edge of the card",
    ];
    let rows = |first: usize| -> Vec<TickRow> {
        (first..first + 50)
            .map(|n| {
                let there = n % titles.len() != 4;
                let length = format!("{} {} {} {}", n % 20 + 1, pick("dk", "m"), n % 60, pick("sn", "s"));
                TickRow {
                    number: n.to_string().into(),
                    third: if there { "" } else { pick("erişilemez", "unavailable") }.into(),
                    available: there,
                    ..tick_row(
                        i32::try_from(n - 1).unwrap_or(0),
                        titles[n % titles.len()],
                        &length,
                        there && n % 7 != 0,
                    )
                }
            })
            .collect()
    };
    let nav = |pages: &[i32], current: i32| -> ModelRc<crate::ListNav> {
        ModelRc::new(VecModel::from(
            pages
                .iter()
                .map(|&p| crate::ListNav {
                    page: p,
                    current: p == current,
                })
                .collect::<Vec<_>>(),
        ))
    };
    a.set_list_rows(ModelRc::new(VecModel::from(rows(1))));
    a.set_list_nav(nav(&[0, 1, -1, 19], 0));
    a.set_list_page(0);
    a.set_list_page_label("1–50 / 1000+ video".into());
    a.set_list_page_check(1);
    a.set_list_chosen_text(pick("857 seçili (20 sayfada)", "857 chosen (on 20 pages)").into());
    a.set_list_all_label(pick("Yüklenenlerin tümü (1000)", "All loaded (1000)").into());
    a.set_list_more(true);
    a.set_list_more_text(
        pick(
            "Listenin ilk 1000 videosu gösteriliyor.",
            "The first 1,000 videos of the list are shown.",
        )
        .into(),
    );
    a.set_list_template("{number} - {title}".into());
    a.set_list_preview("0001 - Every creator in YouTube's GTAVI Livestream!".into());
    save(window, "add-list.png", 800, 800);
    a.set_list_rows(ModelRc::new(VecModel::from(rows(101))));
    a.set_list_nav(nav(&[0, -1, 1, 2, 3, -1, 19], 2));
    a.set_list_page(2);
    a.set_list_page_label("101–150 / 1000+ video".into());
    a.set_list_range("1-20, 45, 60-".into());
    a.set_list_range_error("“60-x” bir numara ya da aralık değil".into());
    a.set_list_confirm("1000 ayrı indirme eklenecek. Devam edilsin mi?".into());
    save(window, "add-list-page3.png", 640, 1100);
    a.set_list_range("".into());
    a.set_list_range_error("".into());
    a.set_list_confirm("".into());
    a.set_list_rows(ModelRc::new(VecModel::from(rows(1)[..20].to_vec())));
    a.set_list_nav(nav(&[0], 0));
    a.set_list_page(0);
    a.set_list_page_label("1–20 / 20+ video".into());
    a.set_list_more(false);
    a.set_list_loading(true);
    a.set_list_loading_text("Okunuyor: 20+ video".into());
    a.set_list_all_label(pick("Yüklenenlerin tümü (20)", "All loaded (20)").into());
    a.set_list_chosen_text(pick("17 seçili", "17 chosen").into());
    save(window, "add-list-loading.png", 640, 1000);
    save(window, "add-list-narrow.png", 520, 800);
    a.set_list_confirm("480 video eklensin mi?".into());
    save(window, "add-list-confirm.png", 800, 800);
    a.set_list_confirm(SharedString::new());
    a.set_list_loading(false);
}

fn render_detail_log(app: &AppWindow, window: &MinimalSoftwareWindow) {
    let log_row = |id, time: &str, level, category, message: &str| crate::LogRow {
        id,
        time: time.into(),
        level,
        category,
        message: message.into(),
        ..crate::LogRow::default()
    };
    let ds = app.global::<DetailState>();
    ds.set_log_rows(ModelRc::new(VecModel::from(vec![
        log_row(3, "14:02:11", 2, 3, "Server asked to slow down (HTTP 429); waiting 4 s"),
        log_row(2, "14:01:58", 1, 2, "8 connections opened"),
        log_row(1, "14:01:57", 1, 1, "Size 5.8 GB, resuming supported"),
    ])));
    ds.set_tab(4);
    save(window, "details-log.png", 1180, 760);
    ds.set_tab(0);
    ds.set_log_rows(ModelRc::default());
}

fn render_stream_connections(app: &AppWindow, window: &MinimalSoftwareWindow, f: &Formats<'_>) {
    use saganak_service::{ConnectionStats, ThreadState, ThreadStats};
    let mut d = item(
        3,
        pick("Bones 1.Sezon 1.Bölüm (1080p).mp4", "Bones S01E01 (1080p).mp4"),
        Status::Downloading,
        1_400 << 20,
        870 << 20,
    );
    d.connections = 8;
    d.mime_type = Some(saganak_stream::hls::MIME.to_owned());
    let track = |size: u64, got: u64| ThreadStats {
        segment: SegmentState {
            start: 0,
            end: Some(size - 1),
            position: got,
        },
        speed: 0,
        state: ThreadState::Receiving,
        error: None,
        retry_at: None,
        worker: None,
        source: None,
    };
    let threads = vec![
        track(1_310 << 20, 820 << 20),
        track(44 << 20, 21 << 20),
        track(44 << 20, 20 << 20),
    ];
    let conn = |track: usize, segment: usize, received: u64, expected: u64, speed: u64, parts: u32| ConnectionStats {
        state: ThreadState::Receiving,
        track,
        segment,
        segments: if track == 0 { 255 } else { 850 },
        received,
        expected: Some(expected),
        speed,
        parts,
    };
    let idle = ConnectionStats {
        state: ThreadState::Idle,
        received: 0,
        expected: None,
        speed: 0,
        ..conn(0, 0, 0, 0, 0, 12)
    };
    let stream_connections = vec![
        conn(0, 157, 3 << 20, 5 << 20, 6 << 20, 41),
        conn(0, 158, 1 << 20, 5 << 20, 5 << 20, 38),
        conn(1, 409, 30 << 10, 52 << 10, 90 << 10, 130),
        ConnectionStats {
            state: ThreadState::Connecting,
            received: 0,
            speed: 0,
            ..conn(2, 402, 0, 52 << 10, 0, 122)
        },
        conn(0, 159, 512 << 10, 6 << 20, 4 << 20, 40),
        idle.clone(),
        conn(2, 403, 12 << 10, 52 << 10, 80 << 10, 125),
        idle,
    ];
    let track_parts = vec![
        saganak_service::TrackParts {
            done: 156,
            segments: 255,
        },
        saganak_service::TrackParts {
            done: 408,
            segments: 850,
        },
        saganak_service::TrackParts {
            done: 401,
            segments: 850,
        },
    ];
    let live = LiveStats {
        downloaded: 870 << 20,
        total: Some(1_400 << 20),
        speed: 16 << 20,
        eta: Some(35),
        connections: 6,
        history: (0..40u64).map(|i| (10 + (i * 7) % 9) << 20).collect(),
        threads,
        stream_connections,
        track_parts,
        ..LiveStats::default()
    };
    show(app, &[(d.clone(), Some(live.clone()))], comma(), f.units);
    app.set_selected_id(3);
    app.global::<DetailState>().set_tab(1);
    fill(
        &app.global::<DetailState>(),
        &d,
        Some(&live),
        f,
        r"C:\Users\User\Downloads\Sağanak",
    );
    save(window, "details-stream-connections.png", 1180, 760);
    app.global::<DetailState>().set_tab(0);
}

fn check_connection_order(
    app: &AppWindow,
    window: &MinimalSoftwareWindow,
    running: &Download,
    live: &LiveStats,
    f: &Formats<'_>,
) {
    let state = app.global::<DetailState>();
    let order = |column, descending| {
        state.set_parts_sort(column);
        state.set_parts_descending(descending);
        fill(&state, running, Some(live), f, r"C:\Users\User\Downloads\Sağanak");
        state.get_parts_rows().iter().map(|p| p.index).collect::<Vec<_>>()
    };
    state.set_tab(1);
    assert_eq!(order(2, false), [3, 2, 1, 4], "the waiting part stays last");
    state.set_parts_hold(true);
    assert_eq!(order(2, true), [3, 2, 1, 4], "the rows keep their places");
    state.set_parts_hold(false);
    assert_eq!(order(2, true), [1, 2, 3, 4]);
    save(window, "details-connections-sorted.png", 1180, 760);

    let asked = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = Rc::clone(&asked);
    state.on_sort_parts(move |column| seen.borrow_mut().push(column));
    // From above the status bar up to the titles, over the speeds at the end of the rows.
    let x = if MIRRORED.get() { 1180.0 - 1127.0 } else { 1127.0 };
    let mut y = 720.0;
    while asked.borrow().is_empty() && y > 400.0 {
        click(window, x, y, 2);
        y -= 10.0;
    }
    assert_eq!(*asked.borrow(), [4]);
    order(0, false);
    state.set_tab(0);
}

fn render_sources(
    app: &AppWindow,
    window: &MinimalSoftwareWindow,
    running: &Download,
    live: &LiveStats,
    f: &Formats<'_>,
) {
    let source = |host: &str, speed: u64, connections| saganak_service::SourceStats {
        host: host.to_owned(),
        speed,
        connections,
        downloaded: 400 << 20,
        ..saganak_service::SourceStats::default()
    };
    let several = LiveStats {
        sources: vec![
            saganak_service::SourceStats {
                limit: Some(2),
                ..source("releases.ubuntu.com", 8 << 20, 2)
            },
            source("ftp.example.org", 4 << 20, 1),
            saganak_service::SourceStats {
                unused: true,
                error: Some("HTTP 503 Service Unavailable".to_owned()),
                ..source("mirror.example.net", 0, 0)
            },
        ],
        ..live.clone()
    };
    app.global::<DetailState>().set_tab(2);
    fill(
        &app.global::<DetailState>(),
        running,
        Some(&several),
        f,
        r"C:\Users\User\Downloads\Sağanak",
    );
    save(window, "details-sources.png", 1180, 760);
    let state = app.global::<DetailState>();
    let order = |column, descending| {
        state.set_sources_sort(column);
        state.set_sources_descending(descending);
        fill(&state, running, Some(&several), f, r"C:\Users\User\Downloads\Sağanak");
        let hosts = state.get_parts_sources();
        hosts.iter().map(|s| s.host[..3].to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(order(3, false), ["ftp", "rel", "mir"], "one without a speed stays last");
    save(window, "details-sources-sorted.png", 1180, 760);
    state.set_parts_hold(true);
    assert_eq!(order(3, true), ["ftp", "rel", "mir"], "the rows keep their places");
    state.set_parts_hold(false);
    assert_eq!(order(0, false), ["ftp", "mir", "rel"]);
    assert_eq!(order(-1, false), ["rel", "ftp", "mir"]);
    state.set_tab(0);
}

fn render_details(app: &AppWindow, window: &MinimalSoftwareWindow) {
    language("tr");
    dress(app, &desktop(ThemeMode::Dark));
    let tr = tr_units();
    let f = Formats {
        decimal: comma(),
        bits: false,
        units: tr,
    };
    let mut done = item(1, "file.bin", Status::Completed, 8 << 20, 8 << 20);
    done.url = "http://127.0.0.1:58237/file.bin".into();
    done.mime_type = Some("application/octet-stream".into());
    done.etag = Some("\"v1\"".into());
    done.finished_at = Some(done.created_at);
    show(app, &[(done.clone(), None)], comma(), tr);
    app.set_selected_id(1);
    fill(
        &app.global::<DetailState>(),
        &done,
        None,
        &f,
        r"C:\Users\User\Downloads\Sağanak",
    );
    save(window, "details.png", 1180, 760);
    let update = app.global::<crate::UpdateState>();
    update.set_version("0.5.1".into());
    save(window, "details-update.png", 1180, 760);
    update.set_version(slint::SharedString::new());
    app.set_rows(ModelRc::new(VecModel::from(vec![ui_row(&done, None, false, true, &f)])));
    app.global::<DetailState>().set_file_missing(true);
    save(window, "details-missing.png", 1180, 760);
    app.global::<DetailState>().set_file_missing(false);

    let mut running = item(
        2,
        "ubuntu-26.04-desktop-amd64.iso",
        Status::Downloading,
        4_200 << 20,
        1_350 << 20,
    );
    running.connections = 4;
    let part = 1_050u64 << 20;
    let threads = (0..4u64)
        .map(|i| saganak_service::ThreadStats {
            segment: SegmentState {
                start: i * part,
                end: Some((i + 1) * part - 1),
                position: i * part + part / (i + 2),
            },
            speed: 4 << 20,
            state: if i == 3 {
                saganak_service::ThreadState::Idle
            } else {
                saganak_service::ThreadState::Receiving
            },
            error: None,
            retry_at: None,
            worker: (i < 3).then_some(usize::try_from(i).unwrap()),
            source: Some(usize::from(i % 2 == 1)),
        })
        .collect::<Vec<_>>();
    let live = LiveStats {
        downloaded: 1_350 << 20,
        total: Some(4_200 << 20),
        speed: 12 << 20,
        eta: Some(240),
        connections: 3,
        segments: threads.iter().map(|t| t.segment).collect(),
        history: (0..40u64).map(|i| (6 + (i * 7) % 9) << 20).collect(),
        threads,
        ..LiveStats::default()
    };
    show(app, &[(running.clone(), Some(live.clone()))], comma(), tr);
    app.set_selected_id(2);
    fill(
        &app.global::<DetailState>(),
        &running,
        Some(&live),
        &f,
        r"C:\Users\User\Downloads\Sağanak",
    );
    save(window, "details-running.png", 1180, 760);
    let state = app.global::<DetailState>();
    for (tab, name) in [(1, "connections"), (3, "speed")] {
        state.set_tab(tab);
        fill(&state, &running, Some(&live), &f, r"C:\Users\User\Downloads\Sağanak");
        save(window, &format!("details-{name}.png"), 1180, 760);
    }
    state.set_tab(0);
    check_connection_order(app, window, &running, &live, &f);
    app.set_details_right(true);
    save(window, "details-right.png", 1500, 760);
    app.set_details_right(false);
    render_sources(app, window, &running, &live, &f);
    render_stream_connections(app, window, &f);
    render_detail_log(app, window);
    app.set_mirrors_text("https://mirror-1.example/ubuntu.iso\nhttps://mirror-2.example/ubuntu.iso".into());
    app.set_editing_mirrors(true);
    save(window, "details-mirrors.png", 1180, 760);
    app.set_editing_mirrors(false);
    app.set_selected_id(-1);
}

#[allow(clippy::cast_precision_loss)]
fn render_stream(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use saganak_stream::{SegmentStatus, StreamSegmentInfo, StreamSourceInfo};
    let tr = tr_units();
    let mut d = item(
        3,
        pick("Bones 4.Sezon 14.Bölüm (1080p).mp4", "Bones S04E14 (1080p).mp4"),
        Status::Review,
        0,
        0,
    );
    d.mime_type = Some(saganak_stream::hls::MIME.into());
    let segment = |index: usize, status, source: &str| StreamSegmentInfo {
        index,
        start: index as f64 * 6.0,
        duration: 6.0,
        status,
        bytes: if status == SegmentStatus::Done { 2_400_000 } else { 0 },
        error: (status == SegmentStatus::Failed).then(|| "404".to_owned()),
        source: (status == SegmentStatus::Done).then(|| source.to_owned()),
    };
    let video: Vec<_> = (0..420)
        .map(|i| {
            let status = if i % 97 == 40 {
                SegmentStatus::Failed
            } else {
                SegmentStatus::Done
            };
            segment(i, status, if i % 3 == 0 { "fq6ay6al70.com" } else { "gew2tjg5up.com" })
        })
        .collect();
    let source = |host: &str, segments, waiting| StreamSourceInfo {
        host: host.into(),
        segments,
        bytes: segments as u64 * 2_400_000,
        active: 0,
        refused: 3,
        errors: 1,
        last_error: Some("HTTP 429 Too Many Requests".into()),
        waiting: std::time::Duration::from_secs(waiting),
        limit: 3,
        interval_ms: 1500,
    };
    let tracks = vec![
        saganak_service::StreamTrackView {
            audio: false,
            name: None,
            language: None,
            segments: video,
            sources: vec![source("fq6ay6al70.com", 140, 0), source("gew2tjg5up.com", 276, 312)],
        },
        saganak_service::StreamTrackView {
            audio: true,
            name: Some("Turkish".into()),
            language: Some("tr".into()),
            segments: vec![],
            sources: vec![],
        },
    ];
    show(app, &[(d.clone(), None)], comma(), tr);
    app.set_selected_id(3);
    let ds = app.global::<DetailState>();
    ds.set_found(true);
    ds.set_is_stream(true);
    ds.set_tab(5);
    let s = app.global::<StreamState>();
    s.set_track(0);
    s.set_filter(0);
    crate::app::streams::fill(&s, &d, Some(&tracks), false, comma());
    save(window, "stream.png", 1180, 900);
    ds.set_tab(2);
    save(window, "sources.png", 1180, 760);
    ds.set_tab(0);
    ds.set_is_stream(false);
    app.set_selected_id(-1);
}

/// The arrows walk along the days of the chart, and Escape lets go of them.
fn check_chart_keys(w: &StatsWindow, window: &MinimalSoftwareWindow) {
    let chosen = || w.global::<crate::StatsState>().get_selected_bar();
    tab_until(window, slint::platform::Key::RightArrow, || chosen() == 0);
    press(window, slint::platform::Key::End);
    assert_eq!(chosen(), 6, "the last day of the chart");
    press(window, slint::platform::Key::Escape);
    assert_eq!(chosen(), -1);
}

fn render_stats(w: &StatsWindow, window: &MinimalSoftwareWindow) {
    use saganak_domain::stats::{BucketUnit, CategoryStat, DomainStat, FileRow, StatsBucket, StatsPeriod, StatsReport};
    let f = Formats {
        decimal: comma(),
        bits: false,
        units: tr_units(),
    };
    let names = crate::calendar::Names::new(&saganak_i18n::Texts::new(forced_language().as_deref().unwrap_or("tr")));
    let day = 86_400_000;
    let start = jiff::civil::date(2026, 12, 10)
        .to_zoned(jiff::tz::TimeZone::system())
        .unwrap()
        .timestamp()
        .as_millisecond();
    let file = |name: &str, size| FileRow {
        id: 0,
        name: name.into(),
        domain: "releases.ubuntu.com".into(),
        category: "ARCHIVE".into(),
        size,
        active_ms: 90_000,
        download_id: None,
        completed: true,
        finished_at: start,
    };
    let report = StatsReport {
        period: StatsPeriod::Week,
        unit: BucketUnit::Day,
        buckets: [3u64, 0, 12, 7, 26, 9, 15]
            .iter()
            .enumerate()
            .map(|(i, gb)| StatsBucket {
                start: start + i64::try_from(i).unwrap() * day,
                bytes: gb << 28,
                uploaded: (26 - gb) << 27,
            })
            .collect(),
        bytes: 72 << 28,
        uploaded: 38 << 28,
        ratio_percent: 142,
        completed: 34,
        failed: 3,
        average_speed: 18 << 20,
        peak_speed: 96 << 20,
        active_ms: 5_400_000,
        busiest_day: Some((jiff::civil::date(2026, 12, 14), 26 << 28)),
        domains: vec![
            DomainStat {
                domain: "releases.ubuntu.com".into(),
                bytes: 40 << 28,
                files: 4,
            },
            DomainStat {
                domain: "lkm-ypofen.example.com".into(),
                bytes: 22 << 28,
                files: 21,
            },
            DomainStat {
                domain: "github.com".into(),
                bytes: 3 << 28,
                files: 9,
            },
        ],
        categories: vec![
            CategoryStat {
                category: "VIDEO".into(),
                bytes: 30 << 28,
                files: 21,
            },
            CategoryStat {
                category: "ARCHIVE".into(),
                bytes: 25 << 28,
                files: 8,
            },
        ],
        largest: Some(file("ubuntu-26.04-desktop-amd64.iso", 4_200 << 20)),
        fastest: Some(file("ubuntu-26.04-live-server-amd64.iso", 2_900 << 20)),
        all_time_bytes: 1_370 << 28,
        all_time_uploaded: 210 << 28,
        all_time_ratio_percent: 131,
        all_time_files: 81,
        first_record: Some(start - 40 * day),
    };
    let st = w.global::<crate::StatsState>();
    crate::app::stats::fill(&st, &report, &f, &names, None);
    let downloads = save(window, "stats.png", 980, 1500);
    check_chart_keys(w, window);
    save(window, "stats-first.png", 980, 740);
    st.set_show_uploads(true);
    assert_ne!(downloads, save(window, "stats-uploads.png", 980, 1500));
    st.set_show_uploads(false);
    st.set_recording(false);
    assert_ne!(downloads, save(window, "stats-off.png", 980, 1500));
    st.set_recording(true);
    st.set_remove_name("ubuntu-26.04-desktop-amd64-with-a-rather-long-name.iso".into());
    st.set_confirm_remove(true);
    save(window, "stats-remove.png", 980, 740);
    st.set_confirm_remove(false);
    render_stats_days(w, window, report, &f, &names);
}

/// In light and English, with the longest range at the narrowest width that still shows it on the button.
fn render_stats_light(
    w: &StatsWindow,
    window: &MinimalSoftwareWindow,
    report: &saganak_domain::stats::StatsReport,
    f: &Formats<'_>,
) {
    dress_stats(w, ThemeMode::Light);
    language("en");
    let names = crate::calendar::Names::new(&saganak_i18n::Texts::new("en"));
    let (from, to) = (jiff::civil::date(2025, 11, 28), jiff::civil::date(2026, 12, 12));
    let st = w.global::<crate::StatsState>();
    crate::app::stats::fill(&st, report, f, &names, Some(names.span(from, to)));
    save(window, "stats-days-light.png", 940, 740);
    let grid = crate::calendar::grid(to, Some(jiff::civil::date(2026, 12, 20)));
    crate::app::stats::fill_calendar(&st, &names, &grid, Some((from, Some(to))), to);
    st.set_picking(true);
    save(window, "stats-calendar-light.png", 940, 740);
    st.set_picking(false);
    language("tr");
    dress_stats(w, ThemeMode::Dark);
}

fn render_stats_days(
    w: &StatsWindow,
    window: &MinimalSoftwareWindow,
    report: saganak_domain::stats::StatsReport,
    f: &Formats<'_>,
    names: &crate::calendar::Names,
) {
    use saganak_domain::stats::{StatsBucket, StatsPeriod};
    use slint::platform::Key;
    use std::cell::RefCell;
    let (from, to) = (jiff::civil::date(2026, 11, 28), jiff::civil::date(2026, 12, 12));
    let buckets = (0..15)
        .map(|i| StatsBucket {
            start: report.buckets[0].start + (i - 12) * 86_400_000,
            bytes: u64::try_from(i * 7 % 11).unwrap() << 28,
            uploaded: u64::try_from(i * 5 % 7).unwrap() << 27,
        })
        .collect();
    let period = StatsPeriod::Days { from, to };
    let report = saganak_domain::stats::StatsReport {
        period,
        buckets,
        ..report
    };
    let st = w.global::<crate::StatsState>();
    crate::app::stats::fill(&st, &report, f, names, Some(names.span(from, to)));
    save(window, "stats-days.png", 980, 900);
    save(window, "stats-days-narrow.png", 560, 560);
    render_stats_light(w, window, &report, f);
    crate::app::stats::fill(&st, &report, f, names, Some(names.span(from, to)));

    let grid = crate::calendar::grid(to, Some(jiff::civil::date(2026, 12, 20)));
    crate::app::stats::fill_calendar(&st, names, &grid, None, to);
    st.set_picking(true);
    save(window, "stats-calendar-empty.png", 980, 740);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    st.on_move_cursor(move |days| log.borrow_mut().push(format!("move {days}")));
    let log = Rc::clone(&calls);
    st.on_month_shift(move |by| log.borrow_mut().push(format!("month {by}")));
    let log = Rc::clone(&calls);
    st.on_day_picked(move |i| log.borrow_mut().push(format!("pick {i}")));
    let log = Rc::clone(&calls);
    st.on_show_days(move || log.borrow_mut().push("show".into()));
    press(window, Key::Return);
    assert_eq!(calls.borrow().len(), 0, "nothing is picked yet");
    crate::app::stats::fill_calendar(&st, names, &grid, Some((from, Some(to))), to);
    save(window, "stats-calendar.png", 980, 740);
    for key in [Key::RightArrow, Key::UpArrow, Key::PageDown, Key::Space, Key::Return] {
        press(window, key);
    }
    assert_eq!(*calls.borrow(), ["move 1", "move -7", "month 1", "pick 12", "show"]);
    press(window, Key::Escape);
    assert!(!st.get_picking());
}

fn check_log_menu(w: &LogsWindow, window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    let s = w.global::<crate::LogState>();
    let record = |id, message: &str| crate::LogRow {
        id,
        time: "14:02:11".into(),
        level: 1,
        message: message.into(),
        of_download: true,
        can_show: true,
        ..crate::LogRow::default()
    };
    s.set_loaded(true);
    s.set_rows(ModelRc::new(VecModel::from(vec![
        crate::LogRow {
            header: true,
            ..crate::LogRow::default()
        },
        record(1, "Download finished"),
        record(2, "Connection 3 failed"),
    ])));
    let calls = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let (weak, log) = (w.as_weak(), Rc::clone(&calls));
    s.on_key(move |k| {
        log.borrow_mut().push(k.to_string());
        weak.unwrap().global::<crate::LogState>().set_menu_for(2);
    });
    let log = Rc::clone(&calls);
    s.on_copy(move |id, detailed| log.borrow_mut().push(format!("copy {id} {detailed}")));
    let log = Rc::clone(&calls);
    s.on_show_download(move |id| log.borrow_mut().push(format!("show {id}")));
    settle(window, 50);
    press(window, Key::Menu);
    save(window, "logs-menu-keys.png", 1000, 640);
    let waiting = s.get_menu_for();
    press(window, Key::Return);
    chord(window, &[Key::Shift], &SharedString::from(Key::F10));
    settle(window, 100);
    press(window, Key::DownArrow);
    press(window, Key::Return);
    assert_eq!(
        (calls.borrow().join(", "), waiting),
        ("menu, copy 2 false, menu, show 2".to_owned(), -1),
        "the menu is about the record it was asked for"
    );
}

fn render_logs(w: &LogsWindow, window: &MinimalSoftwareWindow) {
    use saganak_domain::log::{LogCategory, LogEntry, LogLevel};
    let names = crate::calendar::Names::new(&saganak_i18n::Texts::new(forced_language().as_deref().unwrap_or("tr")));
    let now = jiff::Timestamp::now().as_millisecond();
    let entry = |id, ago: i64, level, category, message: &str, detail: Option<&str>| LogEntry {
        id,
        time: now - ago,
        level,
        category,
        download_id: None,
        title: Some("ubuntu-26.04-desktop-amd64.iso".into()),
        message: message.into(),
        detail: detail.map(str::to_owned),
        repeat: if id == 2 { 3 } else { 1 },
    };
    let entries = vec![
        entry(
            1,
            5_000,
            LogLevel::Info,
            LogCategory::Queue,
            "Download finished: 4,10 GB in 3 min 40 s",
            None,
        ),
        entry(
            2,
            60_000,
            LogLevel::Warn,
            LogCategory::Http,
            "Server refused a connection (HTTP 429); retrying in 8 s",
            Some("HTTP/1.1 429 Too Many Requests\nretry-after: 8"),
        ),
        entry(
            3,
            120_000,
            LogLevel::Error,
            LogCategory::Connection,
            "Connection 3 failed: connection reset",
            None,
        ),
        entry(
            4,
            90_000_000,
            LogLevel::Debug,
            LogCategory::Probe,
            "Server supports ranges; size 4,10 GB",
            Some("accept-ranges: bytes\ncontent-length: 4404019200"),
        ),
    ];
    let expanded = BTreeSet::from([2]);
    let s = w.global::<crate::LogState>();
    s.set_loaded(true);
    s.set_rows(ModelRc::new(VecModel::from(crate::app::logs::rows(
        &entries, &expanded, &names,
    ))));
    save(window, "logs.png", 1000, 640);
    let keys = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&keys);
    s.on_key(move |k| log.borrow_mut().push(k.into()));
    let copied = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&copied);
    s.on_copy(move |_, _| count.set(count.get() + 1));
    press(window, slint::platform::Key::DownArrow);
    press(window, slint::platform::Key::Return);
    chord(window, &[slint::platform::Key::Control], "c");
    chord(window, &[slint::platform::Key::Control], "f");
    press(window, slint::platform::Key::DownArrow);
    assert_eq!(*keys.borrow(), ["down", "toggle", "copy", "down"]);
    s.set_selected(3);
    save(window, "logs-selected.png", 1000, 640);
    let mut row = s.get_rows().row_data(2).unwrap();
    row.of_download = true;
    row.can_show = true;
    s.set_menu_row(row);
    s.set_menu_x(560.0);
    s.set_menu_y(170.0);
    s.set_menu_asked(1);
    settle(window, 50);
    save(window, "logs-menu.png", 1000, 640);
    assert_eq!(copied.get(), 0, "nothing is copied before it is asked for");
    press(window, slint::platform::Key::Escape);
    settle(window, 50);
    save(window, "logs-narrow.png", 620, 400);
}

fn set_offer_rows(w: &SettingsWindow) {
    let offer_row = |name: &str, gecko, state, detail: &str| crate::OfferRow {
        name: name.into(),
        initial: name[..1].into(),
        gecko,
        state,
        detail: detail.into(),
        ..crate::OfferRow::default()
    };
    w.global::<crate::ExtensionState>()
        .set_rows(ModelRc::new(VecModel::from(vec![
            offer_row("Edge", false, 2, ""),
            offer_row("Chrome", false, 0, "Sürüm 0.3.1"),
            offer_row("Firefox", true, 0, "Sürüm 0.3.1 · İki aydan uzun süredir görülmedi"),
        ])));
}

fn sample_settings() -> saganak_domain::settings::Settings {
    use saganak_domain::site_rules::{RuleFolder, SiteRule};
    saganak_domain::settings::Settings {
        site_rules: vec![
            SiteRule {
                connections: Some(4),
                referer: Some("https://player.example/".into()),
                browser_tls: true,
                ..SiteRule::new("https://www.pichive.online/x")
            },
            SiteRule {
                enabled: false,
                speed_limit: Some(2 * 1024 * 1024),
                folder: Some(RuleFolder {
                    kind: saganak_domain::download::StorageKind::Path,
                    dir_ref: r"D:\Videos".into(),
                }),
                ..SiteRule::new("example.com")
            },
        ],
        queues: vec![
            saganak_domain::queues::Queue {
                paused: true,
                ..saganak_domain::queues::Queue::new("Gece")
            },
            saganak_domain::queues::Queue {
                max_concurrent: 3,
                ..saganak_domain::queues::Queue::new("Videolar")
            },
        ],
        max_concurrent: 3,
        keep_deleted: true,
        ..saganak_domain::settings::Settings::default()
    }
}

fn queue_downloads() -> Vec<Download> {
    let in_queue = |id, queue: &str, status| {
        let mut d = item(id, "x.bin", status, 1, 0);
        d.queue = Some(queue.into());
        d
    };
    vec![
        in_queue(1, "Gece", Status::Queued),
        in_queue(2, "Gece", Status::Queued),
        in_queue(3, "Gece", Status::Paused),
        in_queue(4, "Videolar", Status::Downloading),
        in_queue(5, "Videolar", Status::Queued),
    ]
}

fn render_queue_pages(st: &SettingsState<'_>, window: &MinimalSoftwareWindow) {
    st.set_category(cat::QUEUES);
    st.set_default_queue(2);
    save(window, "settings-queues-default.png", 1000, 720);
    st.set_default_queue(0);
    st.set_queue_index(1);
    st.set_queue_name("gece".into());
    st.set_queue_limit(3);
    st.set_queue_name_problem(1);
    st.set_editing_queue(true);
    save(window, "settings-queue-edit.png", 1000, 720);
    st.set_editing_queue(false);
    st.set_deleting_queue_name("Gece".into());
    st.set_deleting_queue_count(3);
    st.set_deleting_queue(true);
    save(window, "settings-queue-delete.png", 1000, 720);
    st.set_deleting_queue(false);
    let all = st.get_queues();
    st.set_queues(ModelRc::new(VecModel::<crate::QueueItem>::default()));
    save(window, "settings-queues-empty.png", 1000, 720);
    st.set_queues(all);
}

pub(super) fn fill_settings(w: &SettingsWindow) {
    let s = sample_settings();
    let st = w.global::<SettingsState>();
    crate::app::settings_page::fill(
        &st,
        &s,
        saganak_domain::agents::WINDOWS_USER_AGENT,
        r"C:\Users\User\Downloads\Sağanak",
    );
    crate::app::site_rules_page::fill(&st, &s, comma());
    crate::app::queues_page::fill(&st, &s, &queue_downloads(), "Ana kuyruk".into());
    network_rules::fill(&st, &s, network_rules::HOME);
}

fn render_settings(w: &SettingsWindow, window: &MinimalSoftwareWindow) {
    let st = w.global::<SettingsState>();
    let server = |host: &str, connections, pace: &str, banned: &str, bounded| crate::ServerItem {
        host: host.into(),
        connections,
        pace: pace.into(),
        banned_until: banned.into(),
        bounded,
    };
    st.set_servers(ModelRc::new(VecModel::from(vec![
        server("fq6ay6al70.com", 19, pick("1 sn", "1 s"), "", false),
        server("gew2tjg5up.com", 13, "", "16:40", false),
        server("files.example.org", 4, "", "", true),
    ])));
    set_offer_rows(w);
    let status = pick("1a2b3c4 son derlemesi çıktı", "Latest Build 1a2b3c4 is available");
    for (category, name) in [
        (cat::GENERAL, "settings.png"),
        (cat::APPEARANCE, "settings-appearance.png"),
        (cat::UPDATES, "settings-updates.png"),
        (cat::IMPORT, "settings-backup.png"),
        (cat::DOWNLOADS, "settings-downloads.png"),
        (cat::QUEUES, "settings-queues.png"),
        (cat::SPEED, "settings-speed.png"),
        (cat::FILES, "settings-files.png"),
        (cat::DELETING, "settings-deleting.png"),
        (cat::STREAMS, "settings-streams.png"),
        (cat::VIDEO, "settings-video.png"),
        (cat::CONNECTION, "settings-connection.png"),
        (cat::PROXY, "settings-proxy.png"),
        (cat::DNS, "settings-dns.png"),
        (cat::SITE_RULES, "settings-sites.png"),
        (cat::BROWSER, "settings-browser.png"),
        (cat::REMOTE, "settings-remote.png"),
        (cat::ABOUT, "settings-about.png"),
    ] {
        st.set_category(category);
        let updates = category == cat::UPDATES;
        st.set_update_channel(i32::from(updates));
        st.set_update_status(if updates { status } else { "" }.into());
        save(window, name, 1000, 720);
    }
    render_ytdlp_settings(&st, window);
    st.set_category(cat::PROXY);
    st.set_proxy_mode(2);
    st.set_proxy_kind(3);
    st.set_proxy_host("10.0.0.2".into());
    st.set_proxy_port("1080".into());
    st.set_connection_test_ok(true);
    st.set_connection_test("Connected in 182 ms".into());
    save(window, "settings-proxy-manual.png", 1000, 900);
    st.set_proxy_mode(0);
    st.set_connection_test(slint::SharedString::new());
    st.set_category(cat::DNS);
    st.set_dns_mode(1);
    st.set_dns_provider(5);
    st.set_dns_protocol(1);
    save(window, "settings-dns-custom.png", 1000, 900);
    st.set_dns_mode(0);
    st.set_dns_provider(0);
    st.set_dns_protocol(0);
    st.set_category(cat::SERVERS);
    save(window, "settings-servers.png", 1000, 720);
    st.set_servers(ModelRc::default());
    save(window, "settings-servers-empty.png", 1000, 720);
    st.set_showing_libraries(true);
    save(window, "settings-libraries.png", 1000, 720);
    st.set_showing_libraries(false);
    render_queue_pages(&st, window);
    st.set_category(cat::SITE_RULES);
    st.set_rule_index(0);
    st.set_rule_site("pichive.online".into());
    st.set_rule_connections("4".into());
    st.set_rule_referer("https://player.example/".into());
    st.set_rule_browser(true);
    st.set_editing_rule(true);
    save(window, "settings-site-rule.png", 1000, 720);
    st.set_editing_rule(false);
    render_settings_search(w, window);
}

/// A search whose first result was opened: the query and the results stay, the opened one selected.
fn render_settings_search(w: &SettingsWindow, window: &MinimalSoftwareWindow) {
    let st = w.global::<SettingsState>();
    let entries: Vec<crate::SearchEntry> = w.global::<crate::SettingsIndex>().get_entries().iter().collect();
    let query = if forced_language().is_some() { "which" } else { "hangi" };
    let (found, _) = crate::app::settings_search::search(query, &entries, &[]);
    st.set_search_text(query.into());
    st.set_search_opened(
        format!(
            "{}/{}/{}{}{}",
            found[0].category, found[0].anchor, found[0].before, found[0].hit, found[0].after
        )
        .into(),
    );
    st.set_search_results(ModelRc::new(VecModel::from(found)));
    st.set_category(cat::YTDLP);
    save(window, "settings-search.png", 1000, 720);
    let jump = w.global::<crate::SettingsJump>();
    jump.invoke_open(cat::YTDLP, "ytdlp-also-metered-connections".into(), "".into());
    settle(window, 600);
    save(window, "settings-search-open.png", 1000, 720);
    settle(window, 3000);
    jump.invoke_open(
        cat::YTDLP,
        "ytdlp-time-limit-reading-page".into(),
        "ytdlp-advanced".into(),
    );
    settle(window, 600);
    save(window, "settings-search-advanced.png", 1000, 720);
    settle(window, 3000);
    st.set_ytdlp_advanced(false);
    let mut pages = vec![slint::SharedString::new(); 20];
    pages[usize::try_from(cat::DNS).unwrap()] = "DNS".into();
    for (query, name) in [
        ("dns", "settings-search-page.png"),
        ("proxi", "settings-search-typo.png"),
        ("xqzt", "settings-search-none.png"),
    ] {
        let (found, fuzzy) = crate::app::settings_search::search(query, &entries, &pages);
        st.set_search_text(query.into());
        st.set_search_fuzzy(fuzzy);
        st.set_search_opened("".into());
        st.set_search_results(ModelRc::new(VecModel::from(found)));
        save(window, name, 1000, 720);
    }
    check_search_keys(&st, window, &entries, &pages);
    st.set_search_fuzzy(false);
    st.set_search_text("".into());
    st.set_search_results(ModelRc::new(VecModel::from(Vec::<crate::SearchHit>::new())));
    st.set_search_opened("".into());
}

fn render_ytdlp_settings(st: &SettingsState<'_>, window: &MinimalSoftwareWindow) {
    st.set_category(cat::YTDLP);
    st.set_ytdlp_source(3);
    save(window, "settings-ytdlp-missing.png", 1000, 720);
    st.set_ytdlp_source(0);
    st.set_ytdlp_version("2026.12.12".into());
    st.set_ytdlp_checked(pick("Güncellemeler 2 sa önce denetlendi", "Checked for updates 2 h ago").into());
    st.set_ytdlp_latest("2026.12.17.232812".into());
    st.set_ytdlp_previous("2026.12.06".into());
    st.set_ytdlp_channel(1);
    st.set_ytdlp_check(1);
    st.set_ytdlp_auto_update(true);
    st.set_ytdlp_update_on_failure(true);
    st.set_node_source(0);
    st.set_node_version("24.12.0".into());
    st.set_ytdlp_disk("172 MB".into());
    save(window, "settings-ytdlp.png", 1000, 1500);
    st.set_ytdlp_busy(true);
    st.set_ytdlp_progress(0.4);
    st.set_ytdlp_downgrade(
        "Kararlı kanalının en yeni sürümü (2026.12.12), kullanılandan (2026.12.17.232812) daha eski. Yine de kurulsun mu?"
            .into(),
    );
    st.set_ytdlp_pinned("2026.12.06".into());
    st.set_ytdlp_advanced(true);
    st.set_ytdlp_extra_error("--exec".into());
    st.set_ytdlp_timeout(120);
    st.set_ytdlp_cache(10);
    save(window, "settings-ytdlp-busy.png", 1000, 1900);
    st.set_ytdlp_busy(false);
    st.set_ytdlp_downgrade(slint::SharedString::new());
    st.set_ytdlp_pinned(slint::SharedString::new());
    st.set_ytdlp_advanced(false);
}

/// ↓ moves through the results and Enter opens the one it's on; Escape clears the box.
fn check_search_keys(
    st: &SettingsState<'_>,
    window: &MinimalSoftwareWindow,
    entries: &[crate::SearchEntry],
    pages: &[slint::SharedString],
) {
    use slint::platform::Key;
    let (found, _) = crate::app::settings_search::search("dns", entries, pages);
    let second = found[1].clone();
    st.set_search_text("dns".into());
    st.set_search_current(-1);
    st.set_search_results(ModelRc::new(VecModel::from(found)));
    st.set_search_focus(st.get_search_focus() + 1);
    settle(window, 50);
    let press = |key: Key| press(window, key);
    press(Key::DownArrow);
    press(Key::DownArrow);
    assert_eq!(st.get_search_current(), 1);
    press(Key::Return);
    settle(window, 200);
    assert_eq!(st.get_category(), second.category);
    assert_eq!(st.get_search_text(), "dns");
    press(Key::Escape);
    assert_eq!(st.get_search_text(), "");
}
