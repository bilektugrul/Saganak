//! Opens the windows of the statistics, the logs and the requests on the screen: how long that takes, how much memory
//! they keep in the tray, and that they come back as they were.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use slint::ComponentHandle;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;

use super::add_window_test::{Steps, play, private_megabytes};
use crate::{LogState, LogsWindow, RequestsWindow, StatsWindow};

type Made = Rc<RefCell<Option<(StatsWindow, LogsWindow, RequestsWindow)>>>;

fn timed<W: ComponentHandle>(name: &str, make: impl FnOnce() -> W) -> W {
    let started = Instant::now();
    let w = make();
    w.show().unwrap();
    println!("{name} opened in {:?}", started.elapsed());
    w
}

fn open(made: &Made) {
    *made.borrow_mut() = Some((
        timed("statistics", || StatsWindow::new().unwrap()),
        timed("logs", || LogsWindow::new().unwrap()),
        timed("requests", || RequestsWindow::new().unwrap()),
    ));
}

fn with(made: &Made, act: impl Fn(&slint::Window)) {
    let made = made.borrow();
    let (stats, logs, requests) = made.as_ref().unwrap();
    for w in [stats.window(), logs.window(), requests.window()] {
        act(w);
    }
}

fn seen(w: &slint::Window) -> bool {
    // SAFETY: the system checks the handle.
    super::hwnd(w).is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd as HWND) } != 0)
}

fn steps() -> Steps {
    let made = Made::default();
    let mut list: Steps = Vec::new();
    for round in 0..6 {
        let m = Rc::clone(&made);
        list.push(Box::new(move || open(&m)));
        let m = Rc::clone(&made);
        list.push(Box::new(move || {
            with(&m, |w| assert!(seen(w)));
            println!("open {round}: {} MB", private_megabytes());
            m.borrow()
                .as_ref()
                .unwrap()
                .1
                .global::<LogState>()
                .set_query("reset".into());
            with(&m, |w| w.hide().unwrap());
        }));
        let m = Rc::clone(&made);
        list.push(Box::new(move || {
            with(&m, |w| assert!(!seen(w)));
            println!("in the tray {round}: {} MB", private_megabytes());
            with(&m, |w| w.show().unwrap());
        }));
        let m = Rc::clone(&made);
        list.push(Box::new(move || {
            with(&m, |w| assert!(seen(w)));
            let query = m.borrow().as_ref().unwrap().1.global::<LogState>().get_query();
            assert_eq!(query, "reset", "it comes back as it was");
            with(&m, |w| w.hide().unwrap());
            m.borrow_mut().take();
        }));
    }
    list.push(Box::new(|| println!("closed: {} MB", private_megabytes())));
    list
}

#[test]
#[ignore = "opens windows on the screen"]
fn the_windows_go_to_the_tray_and_come_back() {
    play(steps);
}
