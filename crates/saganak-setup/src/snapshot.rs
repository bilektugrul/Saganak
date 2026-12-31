//! Draws the setup's window without a screen, into `target/snapshots` outside GitHub's test runs.

#![allow(clippy::unwrap_used)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use saganak_domain::settings::ThemeMode;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Rgb8Pixel};

use crate::window::{dress, finish};
use crate::work::Failure;
use crate::{InstallPage, InstallStep, SetupWindow, locale};

const WIDTH: u32 = 560;

thread_local! {
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(Rc::clone(&self.0) as Rc<dyn WindowAdapter>)
    }

    fn duration_since_start(&self) -> Duration {
        CLOCK.get()
    }
}

struct Screen {
    surface: Rc<MinimalSoftwareWindow>,
    w: SetupWindow,
}

impl Screen {
    fn open(page: InstallPage, installed: &str) -> Self {
        let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Headless(Rc::clone(&surface)))).unwrap();
        let w = SetupWindow::new().unwrap();
        locale::select(&std::env::var("SAGANAK_SNAPSHOT_LANG").unwrap_or_else(|_| "tr".into()));
        dress(&w, ThemeMode::Dark);
        w.set_version("0.10.0".into());
        w.set_installed(installed.into());
        w.set_folder(r"C:\Users\Ali\AppData\Local\Saganak".into());
        w.set_page(page);
        w.show().unwrap();
        let screen = Self { surface, w };
        screen.draw();
        screen
    }

    fn height(&self) -> u32 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let height = self.w.get_needed().ceil() as u32;
        height
    }

    fn draw(&self) -> Vec<Rgb8Pixel> {
        let height = self.height();
        self.surface.set_size(slint::PhysicalSize::new(WIDTH, height));
        let mut pixels = vec![Rgb8Pixel::default(); (WIDTH * height) as usize];
        for _ in 0..30 {
            CLOCK.set(CLOCK.get() + Duration::from_millis(16));
            slint::platform::update_timers_and_animations();
            self.surface.request_redraw();
            self.surface.draw_if_needed(|r| {
                r.render(&mut pixels, WIDTH as usize);
            });
        }
        pixels
    }

    fn save(&self, name: &str) {
        let pixels = self.draw();
        let height = self.height();
        assert_eq!(height, 440, "{name}");
        if std::env::var_os("CI").is_some() {
            return;
        }
        let folder = std::env::var("SAGANAK_SNAPSHOT_LANG").map_or("snapshots".into(), |l| format!("snapshots-{l}"));
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        let file = std::fs::File::create(dir.join(name)).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), WIDTH, height);
        encoder.set_color(png::ColorType::Rgb);
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
    }

    fn press(&self, key: Key) {
        let text: slint::SharedString = key.into();
        self.surface
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.surface.dispatch_event(WindowEvent::KeyReleased { text });
        self.draw();
    }
}

fn counter() -> (Rc<Cell<u32>>, impl Fn() + 'static) {
    let count = Rc::new(Cell::new(0));
    let own = Rc::clone(&count);
    (count, move || own.set(own.get() + 1))
}

#[test]
fn renders_the_setup() {
    let s = Screen::open(InstallPage::Start, "");
    s.save("setup-new.png");
    s.w.set_installed("0.9.0".into());
    s.save("setup-update.png");
    s.w.set_installed("0.10.0".into());
    s.w.set_same(true);
    s.save("setup-same.png");
    s.w.set_step(InstallStep::Registering);
    s.w.set_percent(77);
    s.w.set_page(InstallPage::Progress);
    s.save("setup-progress.png");
    s.w.set_page(InstallPage::Done);
    s.save("setup-done.png");
    finish(&s.w, Err(Failure::Installer("Error 1603".into())));
    s.save("setup-failed.png");
    dress(&s.w, ThemeMode::Light);
    s.w.set_installed("".into());
    s.w.set_same(false);
    s.w.set_page(InstallPage::Start);
    s.save("setup-light.png");
}

#[test]
fn the_setup_answers_keys() {
    let s = Screen::open(InstallPage::Start, "");
    let (installed, install) = counter();
    let (left, leave) = counter();
    let (stopped, stop) = counter();
    s.w.on_install(install);
    s.w.on_leave(leave);
    s.w.on_stop(stop);

    s.w.set_folder_ready(false);
    s.press(Key::Return);
    assert_eq!(installed.get(), 0, "not into a folder that can't be one");
    s.w.set_folder_ready(true);
    s.press(Key::Return);
    assert_eq!(installed.get(), 1);

    s.w.set_page(InstallPage::Progress);
    s.draw();
    s.press(Key::Return);
    s.press(Key::Escape);
    assert_eq!((installed.get(), stopped.get(), left.get()), (1, 1, 0));

    s.w.set_page(InstallPage::Done);
    s.draw();
    s.press(Key::Return);
    assert_eq!(left.get(), 1);
}

#[test]
fn the_setup_says_how_it_ended() {
    let s = Screen::open(InstallPage::Progress, "");
    finish(&s.w, Err(Failure::Cancelled));
    assert_eq!(s.w.get_page(), InstallPage::Start);
    finish(&s.w, Err(Failure::StayedOpen));
    assert_eq!((s.w.get_page(), s.w.get_stayed_open()), (InstallPage::Failed, true));
    finish(&s.w, Ok(()));
    assert_eq!(s.w.get_page(), InstallPage::Done);
}
