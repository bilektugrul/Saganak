//! Draws the window without a screen into PNG files under `target/snapshots`, to compare with 0.4.0.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::rc::Rc;

use saganak_domain::download::{Download, DownloadId, ErrorKind, Failure, ResumeSupport, Status};
use saganak_domain::format::DurationUnits;
use saganak_domain::segments::SegmentState;
use saganak_domain::settings::{Settings, ThemeMode};
use saganak_service::LiveStats;
use slint::Rgb8Pixel;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::app::details::fill;
use crate::app::{apply_settings, ui_row};
use crate::list::{self, Formats};
use crate::{AddState, AppWindow, DetailState, Pick, StreamState};

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(Rc::clone(&self.0) as Rc<dyn WindowAdapter>)
    }
}

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots")
}

fn save(window: &MinimalSoftwareWindow, name: &str, width: u32, height: u32) {
    window.set_size(slint::PhysicalSize::new(width, height));
    let w = width as usize;
    let mut pixels = vec![Rgb8Pixel::default(); w * height as usize];
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|r| {
            r.render(&mut pixels, w);
        });
    }
    std::fs::create_dir_all(out_dir()).unwrap();
    let file = std::fs::File::create(out_dir().join(name)).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    writer.write_image_data(&bytes).unwrap();
}

fn item(id: i64, name: &str, status: Status, total: u64, downloaded: u64) -> Download {
    let mut d = Download::new(format!("https://example.com/{name}"), name, id);
    d.id = DownloadId(id);
    d.status = status;
    d.total_bytes = Some(total);
    d.downloaded_bytes = downloaded;
    d.probed = true;
    d.resume_support = ResumeSupport::Supported;
    d
}

fn show(window: &AppWindow, items: &[(Download, Option<LiveStats>)], decimal: char, units: DurationUnits<'_>) {
    let f = Formats {
        decimal,
        bits: false,
        units,
    };
    let rows: Vec<_> = items.iter().map(|(d, l)| ui_row(d, l.as_ref(), false, &f)).collect();
    let all: Vec<Download> = items.iter().map(|(d, _)| d.clone()).collect();
    let present: Vec<i32> = list::categories_present(&all, None)
        .into_iter()
        .map(list::category_index)
        .collect();
    window.set_rows(ModelRc::new(VecModel::from(rows)));
    window.set_categories_present(ModelRc::new(VecModel::from(present)));
}

#[test]
fn renders_the_main_window() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(Rc::clone(&window)))).unwrap();
    let app = AppWindow::new().unwrap();
    app.show().unwrap();

    slint::select_bundled_translation("tr").unwrap();
    apply_settings(
        &app,
        &Settings {
            theme_mode: ThemeMode::Dark,
            ..Settings::default()
        },
    );
    let tr = DurationUnits {
        day: "g",
        hour: "sa",
        minute: "dk",
        second: "sn",
    };
    show(
        &app,
        &[(item(1, "file.bin", Status::Completed, 8 << 20, 8 << 20), None)],
        ',',
        tr,
    );
    save(&window, "desktop.png", 1180, 760);

    slint::select_bundled_translation("en").unwrap();
    apply_settings(
        &app,
        &Settings {
            theme_mode: ThemeMode::Light,
            ..Settings::default()
        },
    );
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
    render_details(&app, &window);
    render_stream(&app, &window);
    render_add(&app, &window);
}

fn render_add(app: &AppWindow, window: &MinimalSoftwareWindow) {
    slint::select_bundled_translation("tr").unwrap();
    apply_settings(
        app,
        &Settings {
            theme_mode: ThemeMode::Dark,
            ..Settings::default()
        },
    );
    let a = app.global::<AddState>();
    a.set_text("http://127.0.0.1:8099/master.m3u8".into());
    a.set_link_count(1);
    a.set_probe_state(4);
    a.set_stream_size("1,91 MB".into());
    a.set_stream_resolution("640×360".into());
    a.set_stream_bitrate("800 Kbit/s".into());
    a.set_stream_duration("20 sn".into());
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
    a.set_file_name("master.mp4".into());
    a.set_connections(8);
    a.set_location(r"C:\Users\Ali\Downloads\Sağanak".into());
    let agents: Vec<slint::SharedString> = ["Windows (Chrome)".into(), "Özel".into()].into();
    a.set_agents(ModelRc::new(VecModel::from(agents)));
    app.set_adding(true);
    save(window, "add-stream.png", 640, 900);

    a.set_probe_state(3);
    a.set_resume(1);
    a.set_size("8,00 MB".into());
    a.set_mime("application/octet-stream".into());
    a.set_single_reason(1);
    a.set_file_name("file.bin".into());
    a.set_advanced(true);
    save(window, "add-file.png", 640, 1400);
}

fn render_details(app: &AppWindow, window: &MinimalSoftwareWindow) {
    slint::select_bundled_translation("tr").unwrap();
    apply_settings(
        app,
        &Settings {
            theme_mode: ThemeMode::Dark,
            ..Settings::default()
        },
    );
    let tr = DurationUnits {
        day: "g",
        hour: "sa",
        minute: "dk",
        second: "sn",
    };
    let f = Formats {
        decimal: ',',
        bits: false,
        units: tr,
    };
    let mut done = item(1, "file.bin", Status::Completed, 8 << 20, 8 << 20);
    done.url = "http://127.0.0.1:58237/file.bin".into();
    done.mime_type = Some("application/octet-stream".into());
    done.etag = Some("\"v1\"".into());
    done.finished_at = Some(done.created_at);
    show(app, &[(done.clone(), None)], ',', tr);
    app.set_selected_id(1);
    fill(
        &app.global::<DetailState>(),
        &done,
        None,
        &f,
        r"C:\Users\Ali\Downloads\Sağanak",
    );
    save(window, "details.png", 1180, 760);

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
    show(app, &[(running.clone(), Some(live.clone()))], ',', tr);
    app.set_selected_id(2);
    fill(
        &app.global::<DetailState>(),
        &running,
        Some(&live),
        &f,
        r"C:\Users\Ali\Downloads\Sağanak",
    );
    save(window, "details-running.png", 1180, 1000);
    app.set_selected_id(-1);
}

#[allow(clippy::cast_precision_loss)]
fn render_stream(app: &AppWindow, window: &MinimalSoftwareWindow) {
    use saganak_stream::{SegmentStatus, StreamSegmentInfo, StreamSourceInfo};
    let tr = DurationUnits {
        day: "g",
        hour: "sa",
        minute: "dk",
        second: "sn",
    };
    let mut d = item(3, "Bones 4.Sezon 14.Bölüm (1080p).mp4", Status::Review, 0, 0);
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
    show(app, &[(d.clone(), None)], ',', tr);
    app.set_selected_id(3);
    let _ = app.get_detail_page();
    slint::platform::update_timers_and_animations();
    app.set_detail_page(1);
    let s = app.global::<StreamState>();
    s.set_track(0);
    s.set_filter(0);
    crate::app::streams::fill(&s, &d, Some(&tracks), false, ',');
    save(window, "stream.png", 1180, 900);
    app.set_detail_page(2);
    save(window, "sources.png", 1180, 760);
    app.set_detail_page(0);
    app.set_selected_id(-1);
}
