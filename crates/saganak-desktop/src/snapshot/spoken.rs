//! What a screen reader finds in the windows, and what it can press there.

use std::rc::Rc;

use slint::ComponentHandle;
use slint::private_unstable_api::re_exports::{
    AccessibilityAction, AccessibleRole, AccessibleStringProperty, ItemRc, WindowInner,
};

use super::{fill_settings, open_dark, open_settings, settle};
use crate::SettingsState;
use crate::app::settings_page::cat;

pub(super) fn text(item: &ItemRc, what: AccessibleStringProperty) -> String {
    item.accessible_string_property(what).unwrap_or_default().into()
}

/// Everything with this role in the window, in the order it is read.
pub(super) fn all(window: &slint::Window, role: AccessibleRole) -> Vec<ItemRc> {
    let inner = WindowInner::from_pub(window);
    inner.ensure_tree_instantiated();
    let root = ItemRc::new_root(inner.component());
    let mut found = Vec::new();
    collect(&root, role, &mut found);
    found
}

fn collect(item: &ItemRc, role: AccessibleRole, found: &mut Vec<ItemRc>) {
    if item.is_accessible() && item.accessible_role() == role {
        found.push(item.clone());
    }
    let mut next = item.first_child();
    while let Some(child) = next {
        collect(&child, role, found);
        next = child.next_sibling();
    }
}

#[test]
fn a_screen_reader_answers_a_dialog() {
    let (window, app) = open_dark();
    let confirmed = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&confirmed);
    app.on_delete_confirmed(move |_| count.set(count.get() + 1));
    settle(&window, 50);
    assert_eq!(all(app.window(), AccessibleRole::Groupbox).len(), 0);
    for nth in 0..2 {
        app.set_delete_count(1);
        settle(&window, 50);
        let dialogs = all(app.window(), AccessibleRole::Groupbox);
        assert_eq!(dialogs.len(), 1);
        assert_ne!(text(&dialogs[0], AccessibleStringProperty::Label), "");
        let mut buttons = Vec::new();
        collect(&dialogs[0], AccessibleRole::Button, &mut buttons);
        assert_eq!(buttons.len(), 2, "Delete and Cancel");
        buttons[nth].accessible_action(&AccessibilityAction::Default);
        settle(&window, 50);
        assert_eq!(app.get_delete_count(), 0, "each of them closes the dialog");
    }
    assert_eq!(confirmed.get(), 1, "only one of them deletes");
}

#[test]
fn a_screen_reader_cannot_press_a_disabled_button() {
    let _main = open_dark();
    let (window, w) = open_settings(saganak_domain::settings::ThemeMode::Dark, |w| {
        fill_settings(w);
        w.global::<SettingsState>().set_category(cat::CONNECTION);
    });
    let st = w.global::<SettingsState>();
    let tested = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&tested);
    st.on_test_connection(move || count.set(count.get() + 1));
    let disabled = || -> Vec<ItemRc> {
        all(w.window(), AccessibleRole::Button)
            .into_iter()
            .filter(|b| text(b, AccessibleStringProperty::Enabled) == "false")
            .collect()
    };
    let before = disabled().len();
    st.set_connection_testing(true);
    settle(&window, 50);
    let buttons = disabled();
    assert_eq!(buttons.len(), before + 1);
    for b in &buttons {
        b.accessible_action(&AccessibilityAction::Default);
    }
    assert_eq!(tested.get(), 0);
    st.set_connection_testing(false);
    settle(&window, 50);
    for b in &buttons {
        b.accessible_action(&AccessibilityAction::Default);
    }
    assert_eq!(tested.get(), 1);
}
