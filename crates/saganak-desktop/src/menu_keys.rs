//! Which entry of a menu the keyboard goes to; separators, left out and greyed out entries are passed over.

use slint::{ComponentHandle, Model, ModelRc, SharedString};

use crate::{AppWindow, MenuEntry, MenuKeys, SubMenu};

const SEPARATOR: f32 = 9.0;

pub fn install(w: &AppWindow) {
    let keys = w.global::<MenuKeys>();
    keys.on_step(|entries, from, by| step(&all(&entries), from, by));
    keys.on_find(|entries, from, letter| find(&all(&entries), from, &letter));
    keys.on_find_text(|texts, from, letter| {
        let texts: Vec<SharedString> = texts.iter().collect();
        search(texts.iter().map(SharedString::as_str), from, &letter)
    });
    keys.on_is_letter(|text| text.chars().any(char::is_alphanumeric));
    keys.on_top(|entries, entry, line| top(&all(&entries), entry, line));
    keys.on_sub_of(|submenus, entry| {
        let place = submenus.iter().position(|s: SubMenu| s.of == entry);
        place.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1)
    });
}

fn all(entries: &ModelRc<MenuEntry>) -> Vec<MenuEntry> {
    entries.iter().collect()
}

fn can_be_chosen(e: &MenuEntry) -> bool {
    !e.separator && !e.off && !e.text.is_empty()
}

/// The next entry from `from` on, going round at the ends; `from` may lie before the first or behind the last.
fn step(entries: &[MenuEntry], from: i32, by: i32) -> i32 {
    let len = i32::try_from(entries.len()).unwrap_or(0);
    (1..=len)
        .map(|n| (from + by * n).rem_euclid(len.max(1)))
        .find(|&i| usize::try_from(i).is_ok_and(|i| can_be_chosen(&entries[i])))
        .unwrap_or(-1)
}

fn find(entries: &[MenuEntry], from: i32, letter: &str) -> i32 {
    let names = entries
        .iter()
        .map(|e| if can_be_chosen(e) { e.text.as_str() } else { "" });
    search(names, from, letter)
}

fn search<'a>(names: impl ExactSizeIterator<Item = &'a str> + Clone, from: i32, letter: &str) -> i32 {
    if letter.trim().is_empty() {
        return from;
    }
    crate::type_ahead::find(names, usize::try_from(from).ok(), &letter.to_lowercase())
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(from)
}

fn top(entries: &[MenuEntry], entry: i32, line: f32) -> f32 {
    entries
        .iter()
        .take(usize::try_from(entry).unwrap_or(0))
        .map(|e| {
            if e.separator {
                SEPARATOR
            } else if e.text.is_empty() {
                0.0
            } else {
                line
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> Vec<MenuEntry> {
        let entry = |text: &str| MenuEntry {
            text: text.into(),
            ..MenuEntry::default()
        };
        vec![
            MenuEntry {
                off: true,
                ..entry("Resume")
            },
            entry("Pause"),
            entry(""),
            entry("Restart"),
            MenuEntry {
                separator: true,
                ..MenuEntry::default()
            },
            entry("Properties"),
        ]
    }

    #[test]
    fn steps_over_what_cannot_be_chosen() {
        let m = menu();
        assert_eq!(step(&m, -1, 1), 1, "the first one");
        assert_eq!(step(&m, 1, 1), 3);
        assert_eq!(step(&m, 3, 1), 5);
        assert_eq!(step(&m, 5, 1), 1, "round at the end");
        assert_eq!(step(&m, 1, -1), 5, "round at the start");
        assert_eq!(step(&m, 6, -1), 5, "the last one");
        assert_eq!(step(&[], -1, 1), -1);
        assert_eq!(step(&m[..1], -1, 1), -1, "nothing to choose");
    }

    #[test]
    fn a_letter_goes_to_the_next_entry_that_starts_with_it() {
        let m = menu();
        assert_eq!(find(&m, -1, "p"), 1);
        assert_eq!(find(&m, 1, "P"), 5);
        assert_eq!(find(&m, 1, "r"), 3, "a greyed out entry isn't found");
        assert_eq!(find(&m, 3, "x"), 3);
    }

    #[test]
    fn an_entry_begins_below_those_before_it() {
        let m = menu();
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(near(top(&m, 0, 28.0), 0.0));
        assert!(near(top(&m, 3, 28.0), 56.0));
        assert!(near(top(&m, 5, 28.0), 93.0));
        assert!(near(top(&m, 6, 28.0), 121.0));
    }
}
