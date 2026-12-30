//! Opens the add window on the screen beside the main one, which the tests without a screen can't show.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::platform::{Key, WindowEvent};
use slint::winit_030::winit::event_loop::EventLoop;
use slint::winit_030::winit::platform::windows::EventLoopBuilderExtWindows;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GW_OWNER, GetWindow, HWND_TOP, IsWindowVisible, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
};

use crate::{AddState, AddWindow, AppWindow, Theme};

pub(super) type Steps = Vec<Box<dyn Fn()>>;

pub(super) fn private_megabytes() -> u64 {
    let ask = format!("(Get-Process -Id {}).PrivateMemorySize64", std::process::id());
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ask])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u64>()
        .map_or(0, |bytes| bytes >> 20)
}

fn picture(add: &AddWindow, name: &str) -> Vec<u8> {
    let shot = add.window().take_snapshot().unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(name)).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), shot.width(), shot.height());
    encoder.set_color(png::ColorType::Rgba);
    let bytes: Vec<u8> = shot.as_slice().iter().flat_map(|p| [p.r, p.g, p.b, p.a]).collect();
    encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
    bytes
}

fn press(add: &AddWindow, text: impl Into<SharedString>) {
    let text = text.into();
    add.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    add.window().dispatch_event(WindowEvent::KeyReleased { text });
}

fn open() -> AddWindow {
    let add = AddWindow::new().unwrap();
    crate::menu_keys::install(&add.global());
    let settings = saganak_domain::settings::Settings::default();
    let scheme = crate::theme::scheme(settings.theme_mode, settings.accent, true);
    crate::app::paint_theme(&add.global::<Theme>(), &scheme, &settings);
    let queues = ["Main queue", "Night"].map(SharedString::from).to_vec();
    add.global::<AddState>()
        .set_queues(ModelRc::new(VecModel::from(queues)));
    add.global::<AddState>().set_adding(true);
    let screen = super::work_area(None).unwrap();
    let (x, y) = screen.place(screen, (640, 500));
    add.window().set_size(slint::LogicalSize::new(640.0, 500.0));
    add.window().set_position(slint::PhysicalPosition::new(x, y));
    add.show().unwrap();
    add
}

fn above(front: isize, back: isize) -> bool {
    let mut at = back as HWND;
    // SAFETY: walks the handles the system hands out until there are no more.
    while !at.is_null() {
        at = unsafe { GetWindow(at, GW_HWNDPREV) };
        if at as isize == front {
            return true;
        }
    }
    false
}

/// The steps, each run a moment after the one before it.
fn steps(main: Rc<AppWindow>) -> Steps {
    let add: Rc<RefCell<Option<AddWindow>>> = Rc::default();
    let started = Rc::new(Cell::new(Instant::now()));
    let memory = Rc::new(Cell::new(0));
    let mut list: Steps = Vec::new();
    let (a, s) = (Rc::clone(&add), Rc::clone(&started));
    list.push(Box::new(move || {
        s.set(Instant::now());
        *a.borrow_mut() = Some(open());
        println!("opened in {:?}", s.get().elapsed());
    }));
    let (a, m) = (Rc::clone(&add), Rc::clone(&main));
    list.push(Box::new(move || {
        let add = a.borrow();
        let add = add.as_ref().unwrap();
        let hwnd = super::hwnd(add.window()).unwrap();
        assert_ne!(unsafe { IsWindowVisible(hwnd as HWND) }, 0);
        assert!(!m.window().is_visible(), "the main window stays hidden");
        let (scale, size) = (add.window().scale_factor(), add.window().size());
        println!("scale {scale}, size {size:?}, at {:?}", add.window().position());
        let logical = size.to_logical(scale);
        assert!(
            (logical.width - 640.0).abs() < 2.0 && (logical.height - 500.0).abs() < 2.0,
            "it opens at the size it was given"
        );
        add.window().dispatch_event(WindowEvent::WindowActiveChanged(true));
        press(add, "h");
        press(add, "i");
        assert_eq!(add.global::<AddState>().get_text(), "hi", "the links have the focus");
        assert_eq!(m.global::<AddState>().get_text(), "", "each window has its own state");
        picture(add, "second-window.png");
        m.show().unwrap();
    }));
    let (a, m) = (Rc::clone(&add), Rc::clone(&main));
    list.push(Box::new(move || {
        let add = a.borrow();
        let add = add.as_ref().unwrap();
        let (front, back) = (super::hwnd(add.window()).unwrap(), super::hwnd(m.window()).unwrap());
        super::set_owner(front, Some(back));
        assert_eq!(unsafe { GetWindow(front as HWND, GW_OWNER) } as isize, back);
        assert!(above(front, back), "it comes to the front with its owner");
        // What a click on the main window does.
        unsafe { SetWindowPos(back as HWND, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE) };
        let before = picture(add, "second-window-shut.png");
        for _ in 0..4 {
            press(add, Key::Tab);
        }
        assert_ne!(before, picture(add, "second-window-tab.png"), "Tab moves inside it");
    }));
    let (a, m) = (Rc::clone(&add), main);
    list.push(Box::new(move || {
        let add = a.borrow();
        let add = add.as_ref().unwrap();
        let (front, back) = (super::hwnd(add.window()).unwrap(), super::hwnd(m.window()).unwrap());
        assert!(above(front, back), "the owned window stays in front");
        m.hide().unwrap();
    }));
    for round in 0..6 {
        let (a, kept) = (Rc::clone(&add), Rc::clone(&memory));
        list.push(Box::new(move || {
            let shut = a.borrow_mut().take();
            if let Some(shut) = shut {
                shut.hide().unwrap();
            }
        }));
        let a = Rc::clone(&add);
        list.push(Box::new(move || {
            let now = private_megabytes();
            println!("closed {round}: {now} MB");
            if round == 1 {
                kept.set(now);
            }
            assert!(round < 2 || now < kept.get() + 40, "the memory comes back");
            *a.borrow_mut() = Some(open());
        }));
    }
    list
}

/// Runs the steps in the system's own event loop.
pub(super) fn play(steps: impl FnOnce() -> Steps) {
    let mut events = EventLoop::with_user_event();
    events.with_any_thread(true);
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("skia".into())
        .with_winit_event_loop_builder(events)
        .select()
        .unwrap();
    let steps = steps();
    let at = Rc::new(Cell::new(0));
    let done = Rc::clone(&at);
    let count = steps.len();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(700),
        move || match steps.get(at.get()) {
            Some(step) => {
                step();
                at.set(at.get() + 1);
            }
            None => slint::quit_event_loop().unwrap(),
        },
    );
    slint::run_event_loop_until_quit().unwrap();
    assert_eq!(done.get(), count, "every step ran");
}

#[test]
#[ignore = "opens windows on the screen"]
fn the_add_window_opens_beside_a_hidden_main_window() {
    play(|| {
        let main = Rc::new(AppWindow::new().unwrap());
        crate::locale::select("en");
        steps(main)
    });
}
