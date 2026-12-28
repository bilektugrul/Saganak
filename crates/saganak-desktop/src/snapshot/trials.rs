//! Small windows that show how Slint behaves where the interface depends on it.

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, PointerEventButton, WindowEvent};

use super::*;

slint::slint! {
    import { ListView } from "std-widgets.slint";

    export component TableTrial inherits Window {
        in property <bool> rtl;
        in-out property <length> first: 300px;
        out property <length> content-x <=> list.content-x;
        property <length> wide: root.first + 600px;
        property <length> overflow: max(0px, root.wide - list.visible-width);
        changed overflow => { if (root.rtl) { list.content-x = -root.overflow; } }
        public function show-row(i: int) { list.ensure-row-visible(i, ScrollBehavior.instant); }
        background: white;
        Rectangle {
            y: 0;
            height: 30px;
            clip: true;
            Rectangle {
                x: list.content-x;
                width: root.wide;
                Rectangle {
                    x: root.rtl ? parent.width - root.first - 100px : root.first;
                    width: 100px;
                    background: red;
                }
                TouchArea {
                    x: root.rtl ? parent.width - root.first - 5px : root.first - 5px;
                    width: 10px;
                    property <length> grab;
                    pointer-event(e) => { if (e.kind == PointerEventKind.down) { self.grab = self.mouse-x; } }
                    moved => { root.first += root.rtl ? self.grab - self.mouse-x : self.mouse-x - self.grab; }
                }
            }
        }
        list := ListView {
            y: 30px;
            width: parent.width;
            height: parent.height - 30px;
            content-width: max(self.visible-width, root.wide);
            for i in 200: Rectangle {
                width: list.content-width;
                height: 32px;
                Rectangle {
                    x: root.rtl ? parent.width - root.first - 100px : root.first;
                    width: 100px;
                    background: lime;
                }
                Rectangle {
                    x: root.rtl ? -list.content-x : -list.content-x + list.visible-width - self.width;
                    y: 8px;
                    width: 40px;
                    height: 16px;
                    background: blue;
                }
            }
        }
    }

    export component MenuTrial inherits Window {
        in-out property <int> current: -1;
        in-out property <int> picked: -1;
        in-out property <int> below;
        in-out property <string> reasons;
        public function open() { menu.show(); }
        forward-focus: keys;
        keys := FocusScope {
            focus-gained(reason) => { root.reasons += reason == FocusReason.popup-activation ? "+popup" : "+"; }
            focus-lost(reason) => { root.reasons += reason == FocusReason.popup-activation ? "-popup" : "-"; }
            key-pressed(e) => { root.below += 1; accept }
        }
        menu := PopupWindow {
            x: 20px;
            y: 20px;
            width: 100px;
            height: 100px;
            close-policy: PopupClosePolicy.close-on-click-outside;
            forward-focus: menu-keys;
            menu-keys := FocusScope {
                key-pressed(e) => {
                    if (e.text == Key.Escape) { return reject; }
                    if (e.text == Key.DownArrow) { root.current += 1; }
                    if (e.text == Key.Return) {
                        root.picked = root.current;
                        menu.close();
                    }
                    accept
                }
                Rectangle { background: blue; }
            }
        }
    }
}

fn first_of(pixels: &[Rgb8Pixel], row: usize, color: (u8, u8, u8)) -> Option<usize> {
    pixels[row * 500..(row + 1) * 500]
        .iter()
        .position(|p| (p.r, p.g, p.b) == color)
}

fn scroll(window: &MinimalSoftwareWindow, delta_x: f32, delta_y: f32) {
    window.dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(250.0, 200.0),
        delta_x,
        delta_y,
    });
    settle(window, 1000);
}

/// Where the header's and the rows' second column begin, and the button that stays at the end.
fn places(window: &MinimalSoftwareWindow) -> (Option<usize>, Option<usize>, Option<usize>) {
    let pixels = render(window, 500, 300);
    (
        first_of(&pixels, 10, (255, 0, 0)),
        first_of(&pixels, 150, (0, 255, 0)).or_else(|| first_of(&pixels, 34, (0, 255, 0))),
        (150..190).find_map(|row| first_of(&pixels, row, (0, 0, 255))),
    )
}

fn drag(window: &MinimalSoftwareWindow, from: f32, to: f32) {
    let at = |x: f32| slint::LogicalPosition::new(x, 10.0);
    window.dispatch_event(WindowEvent::PointerMoved { position: at(from) });
    window.dispatch_event(WindowEvent::PointerPressed {
        position: at(from),
        button: PointerEventButton::Left,
    });
    settle(window, 50);
    for i in 1..=5u8 {
        window.dispatch_event(WindowEvent::PointerMoved {
            position: at(from + (to - from) * f32::from(i) / 5.0),
        });
        settle(window, 20);
    }
    window.dispatch_event(WindowEvent::PointerReleased {
        position: at(to),
        button: PointerEventButton::Left,
    });
    settle(window, 50);
}

#[test]
fn a_table_scrolls_sideways_with_its_header() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(Rc::clone(&window)))).unwrap();
    let table = TableTrial::new().unwrap();
    table.show().unwrap();
    window.set_size(slint::PhysicalSize::new(500, 300));
    settle(&window, 100);
    assert_eq!(places(&window), (Some(300), Some(300), Some(460)));

    scroll(&window, -100.0, 0.0);
    assert_eq!(places(&window), (Some(200), Some(200), Some(460)), "sideways");
    scroll(&window, 0.0, -640.0);
    assert_eq!(places(&window), (Some(200), Some(200), Some(460)), "down");
    table.invoke_show_row(150);
    settle(&window, 100);
    assert_eq!(places(&window), (Some(200), Some(200), Some(460)), "to a row");
    drag(&window, 200.0, 240.0);
    assert_eq!(
        places(&window),
        (Some(240), Some(240), Some(460)),
        "the edge follows the mouse"
    );

    table.set_rtl(true);
    table.set_first(320.0);
    settle(&window, 100);
    assert!((table.get_content_x() + 420.0).abs() < 1.0, "{}", table.get_content_x());
    assert_eq!(places(&window), (Some(80), Some(80), Some(0)), "from the right");
    scroll(&window, 100.0, 0.0);
    assert_eq!(places(&window), (Some(180), Some(180), Some(0)), "towards the end");
}

#[test]
fn a_popup_takes_the_keys_and_gives_the_focus_back() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(Rc::clone(&window)))).unwrap();
    let trial = MenuTrial::new().unwrap();
    trial.show().unwrap();
    window.set_size(slint::PhysicalSize::new(300, 300));
    settle(&window, 50);
    press(&window, Key::DownArrow);
    assert_eq!(trial.get_below(), 1, "the window has the focus first");
    trial.invoke_open();
    settle(&window, 50);
    press(&window, Key::DownArrow);
    press(&window, Key::DownArrow);
    press(&window, Key::Return);
    assert_eq!((trial.get_picked(), trial.get_below()), (1, 1));
    trial.invoke_open();
    settle(&window, 50);
    press(&window, Key::Escape);
    press(&window, Key::DownArrow);
    assert_eq!(trial.get_below(), 2, "Escape closes it and the focus goes back");
    assert_eq!(trial.get_reasons(), "+-popup+popup-popup+popup");
}
