//! How far a language's translation is, and whether the app offers it.

use crate::catalog::{Packed, packed};
use crate::languages::{LANGUAGES, Language, english, negotiate};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Complete,
    /// Offered with its share; what is missing shows in English.
    InProgress,
    /// Too little to be of use yet.
    Hidden,
}

const COMPLETE: u32 = 95;
/// A language the system asks for is chosen by itself only from this share on.
const BY_ITSELF: u32 = 80;
const OFFERED: u32 = 20;

/// The translated share in whole percents.
pub fn percent(language: &Language) -> u32 {
    if language == english() {
        return 100;
    }
    crate::own::percent(language).unwrap_or_else(|| packed(language.code).map_or(0, share))
}

fn share(p: &Packed) -> u32 {
    (p.done * 100).checked_div(p.total).unwrap_or(0)
}

/// Whether part of the translation was written by a machine and not yet read by a person.
pub fn by_machine(language: &Language) -> bool {
    packed(language.code).is_some_and(|p| p.machine > 0)
}

/// The people named in the language's file.
pub fn translators(language: &Language) -> &'static [&'static str] {
    packed(language.code).map_or(&[], |p| p.translators)
}

pub fn tier(language: &Language) -> Tier {
    let percent = percent(language);
    if crate::own::percent(language).is_some() {
        return rate(percent.max(OFFERED), false, false);
    }
    rate(percent, by_machine(language), language.hidden)
}

const fn rate(percent: u32, machine: bool, hidden: bool) -> Tier {
    if hidden || percent < OFFERED {
        Tier::Hidden
    } else if percent >= COMPLETE && !machine {
        Tier::Complete
    } else {
        Tier::InProgress
    }
}

/// The languages people can choose, by their own names.
pub fn offered() -> Vec<&'static Language> {
    let mut list: Vec<&Language> = LANGUAGES.iter().filter(|l| tier(l) != Tier::Hidden).collect();
    list.sort_by_key(|l| l.native.to_lowercase());
    list
}

/// The language for the tags the system prefers.
pub fn for_system<T: AsRef<str>>(tags: impl IntoIterator<Item = T>) -> &'static Language {
    negotiate(tags, |l| tier(l) != Tier::Hidden && percent(l) >= BY_ITSELF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_make_tiers() {
        assert_eq!(rate(95, false, false), Tier::Complete);
        assert_eq!(rate(100, true, false), Tier::InProgress);
        assert_eq!(rate(94, false, false), Tier::InProgress);
        assert_eq!(rate(19, false, false), Tier::Hidden);
        assert_eq!(rate(100, false, true), Tier::Hidden);
    }

    #[test]
    fn english_and_turkish_are_complete() {
        let [en, tr] = ["en", "tr"].map(|c| crate::languages::find(c).unwrap());
        assert_eq!((tier(en), percent(tr), tier(tr)), (Tier::Complete, 100, Tier::Complete));
        assert_eq!(for_system(["tr-TR", "en-US"]).code, "tr");
        assert_eq!(for_system(["xx", "en-GB"]).code, "en");
    }
}
