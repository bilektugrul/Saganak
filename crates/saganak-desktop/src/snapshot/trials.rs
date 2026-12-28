//! Small windows that show how Slint behaves where the interface depends on it.

use slint::platform::Key;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

use super::*;

slint::slint! {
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
