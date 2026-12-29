//! The download list with a bit of everything in it, in every size, theme and density.

use saganak_domain::download::{Download, ErrorKind, Failure, Status};
use saganak_domain::segments::SegmentState;
use saganak_domain::settings::{ListDensity, Settings, ThemeMode};
use saganak_service::{LiveStats, ThreadState, ThreadStats};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::{comma, item, language, open, pick, save, show, tr_units};
use crate::app::ui_row;
use crate::list::Formats;
use crate::{AppWindow, DetailState};

const MB: u64 = 1 << 20;

fn live(d: &Download, speed: u64, eta: u64, parts: u64) -> LiveStats {
    let total = d.total_bytes.unwrap_or_default();
    let part = total / parts;
    let threads: Vec<ThreadStats> = (0..parts)
        .map(|i| ThreadStats {
            segment: SegmentState {
                start: i * part,
                end: Some((i + 1) * part - 1),
                position: i * part + part * (90 - i * 8) / 100,
            },
            speed: speed / parts,
            state: ThreadState::Receiving,
            error: None,
            retry_at: None,
            worker: usize::try_from(i).ok(),
            source: Some(0),
        })
        .collect();
    LiveStats {
        downloaded: d.downloaded_bytes,
        total: Some(total),
        speed,
        eta: Some(eta),
        connections: threads.len(),
        segments: threads.iter().map(|t| t.segment).collect(),
        active_ms: 58_000,
        history: (0..40u64).map(|i| (9 + (i * 7) % 9) * MB).collect(),
        threads,
        ..LiveStats::default()
    }
}

type Shown = (Download, Option<LiveStats>);

fn running(
    id: i64,
    (turkish, english): (&'static str, &'static str),
    total: u64,
    percent: u64,
    speed: u64,
    eta: u64,
    parts: u64,
) -> Shown {
    let mut d = item(
        id,
        pick(turkish, english),
        Status::Downloading,
        total * MB,
        total * MB * percent / 100 + 1,
    );
    d.created_at = 1_798_525_800_000;
    let live = live(&d, speed, eta, parts);
    (d, Some(live))
}

fn resting(
    id: i64,
    (turkish, english): (&'static str, &'static str),
    status: Status,
    total: u64,
    percent: u64,
) -> Shown {
    let name = pick(turkish, english);
    (item(id, name, status, total * MB, total * MB * percent / 100), None)
}

fn at_work() -> Vec<Shown> {
    vec![
        running(
            1,
            (
                "Gökyüzü belgeseli 1. bölüm (1080p).mp4",
                "Sky documentary, episode 1 (1080p).mp4",
            ),
            1403,
            62,
            16 * MB,
            35,
            7,
        ),
        running(
            2,
            ("Açık film arşivi 2026", "Open film archive 2026"),
            18_842,
            50,
            8 * MB,
            1080,
            5,
        ),
        running(
            3,
            (
                "ornek-linux-26.10-masaustu-amd64.iso",
                "sample-linux-26.10-desktop-amd64.iso",
            ),
            6052,
            88,
            2 * MB,
            330,
            4,
        ),
        running(
            4,
            ("harita-verisi-turkiye.zip", "map-data-europe.zip"),
            842,
            12,
            940 << 10,
            780,
            1,
        ),
    ]
}

fn at_rest() -> Vec<Shown> {
    let mut failed = item(
        5,
        pick("yazi-tipleri-tam-paket.7z", "font-collection.7z"),
        Status::Failed,
        214 * MB,
        66 * MB,
    );
    failed.failure = Some(Failure {
        kind: ErrorKind::LinkExpired,
        message: None,
    });
    vec![
        (failed, None),
        resting(
            6,
            (
                "Konferans kaydı - açılış oturumu.mkv",
                "Conference recording - opening session.mkv",
            ),
            Status::Queued,
            3277,
            0,
        ),
        resting(
            7,
            ("Oda müziği kayıtları.flac", "Chamber music recordings.flac"),
            Status::Queued,
            486,
            0,
        ),
        resting(
            8,
            ("Dağ yürüyüşü 4K.mp4", "Mountain hike 4K.mp4"),
            Status::Paused,
            7936,
            54,
        ),
        resting(
            9,
            ("yedek-fotograflar-2025.tar.gz", "photo-backup-2025.tar.gz"),
            Status::Paused,
            12_390,
            91,
        ),
        resting(
            10,
            ("Ders notları 2026.pdf", "Lecture notes 2026.pdf"),
            Status::Completed,
            24,
            100,
        ),
        resting(
            11,
            ("saganak-kaynak.tar.zst", "saganak-source.tar.zst"),
            Status::Completed,
            61,
            100,
        ),
        resting(12, ("Şehir planı.dwg", "City plan.dwg"), Status::Completed, 118, 100),
    ]
}

fn downloads() -> Vec<Shown> {
    let mut all = at_work();
    all.extend(at_rest());
    all
}

fn dress(app: &AppWindow, theme_mode: ThemeMode, density: ListDensity) {
    super::dress(
        app,
        &Settings {
            density,
            ..super::desktop(theme_mode)
        },
    );
    app.set_status_down(pick("27,4 MB/s", "27.4 MB/s").into());
    app.set_status_up(pick("1,6 MB/s", "1.6 MB/s").into());
}

fn fill(app: &AppWindow, decimal: char) {
    let units = tr_units();
    let all = downloads();
    show(app, &all, decimal, units);
    let f = Formats {
        decimal,
        bits: false,
        units,
    };
    let rows = app.get_rows();
    let (d, live) = &all[0];
    rows.set_row_data(0, ui_row(d, live.as_ref(), true, false, &f));
    let mut torrent = rows.row_data(1).unwrap();
    torrent.torrent = true;
    torrent.up_speed = "1.2 MB/s".into();
    torrent.peers = 24;
    rows.set_row_data(1, torrent);
    app.set_selected_count(1);
    app.set_selected_id(1);
    app.set_selected_size(pick("1,37 GB", "1.37 GB").into());
    app.set_selection_can_pause(true);
    app.set_status_count(pick("24 indirme", "24 downloads").into());
    app.set_status_active(pick("6 etkin", "6 active").into());
    app.set_status_sharing(pick("2 paylaşılıyor", "2 sharing").into());
    app.set_engine_line(
        pick(
            "Port 51413 · DHT 312 · 212 GB boş",
            "Port 51413 · DHT 312 · 212 GB free",
        )
        .into(),
    );
    app.set_queue_names(ModelRc::new(VecModel::from(vec![SharedString::from(pick(
        "Gece indir",
        "At night",
    ))])));
    app.set_queue_counts(ModelRc::new(VecModel::from(vec![21, 3])));
    app.global::<crate::RequestsState>().set_count(2);
    crate::app::sidebar::paint_filter_menu(app);
    crate::app::details::fill(
        &app.global::<DetailState>(),
        d,
        live.as_ref(),
        &f,
        pick(r"D:\İndirilenler\Video", r"D:\Downloads\Video"),
    );
}

#[test]
fn renders_the_showcase() {
    let (window, app) = open();
    language("tr");
    fill(&app, comma());
    for (name, theme_mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
        dress(&app, theme_mode, ListDensity::Normal);
        for (width, height) in [(720, 480), (900, 760), (1180, 760), (1920, 1080)] {
            save(&window, &format!("show-{name}-{width}.png"), width, height);
        }
    }
    dress(&app, ThemeMode::Dark, ListDensity::Compact);
    save(&window, "show-tight.png", 1180, 760);
    dress(&app, ThemeMode::Dark, ListDensity::Comfortable);
    save(&window, "show-roomy.png", 1180, 760);
    dress(&app, ThemeMode::Dark, ListDensity::Normal);
    app.set_details_right(true);
    save(&window, "show-right.png", 1500, 760);
    app.global::<crate::Locale>().set_rtl(true);
    save(&window, "show-rtl-right.png", 1500, 760);
    app.global::<crate::Locale>().set_rtl(false);
    app.set_details_right(false);
    app.set_details_open(false);
    save(&window, "show-list-only.png", 1180, 760);
    app.global::<crate::Locale>().set_rtl(true);
    save(&window, "show-rtl-list-only.png", 1180, 760);
    app.set_details_open(true);
    save(&window, "show-rtl.png", 1180, 760);
    app.global::<crate::Locale>().set_rtl(false);
    app.global::<crate::SideFolds>().set_categories(true);
    app.set_category_filter(1);
    save(&window, "sidebar-folded.png", 1180, 760);
    app.set_category_filter(-1);
    app.global::<crate::SideFolds>().set_categories(false);
    app.set_rows(ModelRc::new(VecModel::default()));
    app.set_selected_count(0);
    app.set_selected_id(-1);
    let total = app.global::<crate::TotalState>();
    total.set_down(pick("27,4 MB/s", "27.4 MB/s").into());
    total.set_up(pick("1,6 MB/s", "1.6 MB/s").into());
    let history: Vec<f32> = (0..60u16).map(|i| 0.3 + f32::from((i * 7) % 11) * 0.06).collect();
    total.set_path(crate::detail::graph_path(&history).into());
    total.set_points(60);
    save(&window, "detail-none.png", 1180, 760);
    save(&window, "show-empty.png", 1180, 760);
}
