//! Jumping to a download by typing the start of its name.

use std::time::{Duration, Instant};

const PAUSE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct TypeAhead {
    typed: String,
    last: Option<Instant>,
}

impl TypeAhead {
    /// Adds a typed character, starting over after a pause; returns what has been typed so far.
    pub fn push(&mut self, c: char, now: Instant) -> &str {
        if self.last.is_none_or(|t| now.duration_since(t) > PAUSE) {
            self.typed.clear();
        }
        self.last = Some(now);
        self.typed.extend(c.to_lowercase());
        &self.typed
    }
}

/// Whether a key's text is a character to search names with.
pub fn searchable(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    (chars.next().is_none() && !c.is_control() && !c.is_whitespace() && !('\u{E000}'..='\u{F8FF}').contains(&c))
        .then_some(c)
}

/// The row whose name starts with `typed`, searching on from `current` and wrapping around. A single letter moves on
/// past the current row, so pressing it again steps through the names that start with it.
pub fn find<'a>(
    names: impl ExactSizeIterator<Item = &'a str> + Clone,
    current: Option<usize>,
    typed: &str,
) -> Option<usize> {
    let len = names.len();
    if len == 0 || typed.is_empty() {
        return None;
    }
    let repeat = typed.chars().count() == 1;
    let start = match current {
        Some(c) if repeat => c + 1,
        Some(c) => c,
        None => 0,
    };
    let names: Vec<&str> = names.collect();
    (0..len)
        .map(|i| (start + i) % len)
        .find(|&i| names[i].to_lowercase().starts_with(typed))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 4] = ["Alpha.zip", "beta.iso", "Bravo.mkv", "Ánkara.mp4"];

    #[test]
    fn one_letter_steps_through_matching_names() {
        let names = || NAMES.iter().copied();
        assert_eq!(find(names(), None, "b"), Some(1));
        assert_eq!(find(names(), Some(1), "b"), Some(2));
        assert_eq!(find(names(), Some(2), "b"), Some(1));
        assert_eq!(find(names(), Some(0), "á"), Some(3));
        assert_eq!(find(names(), Some(0), "x"), None);
    }

    #[test]
    fn longer_text_stays_on_the_current_name_while_it_matches() {
        let names = || NAMES.iter().copied();
        assert_eq!(find(names(), Some(2), "br"), Some(2));
        assert_eq!(find(names(), Some(1), "br"), Some(2));
    }

    #[test]
    fn typing_starts_over_after_a_pause() {
        let mut t = TypeAhead::default();
        let now = Instant::now();
        assert_eq!(t.push('B', now), "b");
        assert_eq!(t.push('r', now + Duration::from_millis(200)), "br");
        assert_eq!(t.push('a', now + Duration::from_millis(900)), "a");
    }

    #[test]
    fn only_plain_characters_search() {
        assert_eq!(searchable("a"), Some('a'));
        assert_eq!(searchable(" "), None);
        assert_eq!(searchable("\u{1b}"), None);
        assert_eq!(searchable("\u{F700}"), None);
        assert_eq!(searchable("ab"), None);
    }
}
