//! Translations a translator tries out: PO files in a folder of the app's data, over the built-in ones.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{PoisonError, RwLock};

use crate::languages::{Language, find};
use crate::po;

struct Own {
    texts: String,
    percent: u32,
}

static OWN: RwLock<BTreeMap<&str, Own>> = RwLock::new(BTreeMap::new());

/// How a text without a translation shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    English,
    /// English in brackets, so a translator sees it.
    Marked,
    /// Longer and accented, to find texts that don't fit or that can't be translated.
    Pseudo,
}

static MISSING: AtomicU8 = AtomicU8::new(Missing::English as u8);

/// Reads `<code>.po` of each language again; returns the files with lines that can't be read, and those lines.
pub fn load(folder: &Path) -> Vec<(String, Vec<usize>)> {
    let mut own = BTreeMap::new();
    let mut problems = Vec::new();
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = file.path();
        let (Some(name), Some(code)) = (path.file_name(), path.file_stem().and_then(|s| s.to_str())) else {
            continue;
        };
        if path.extension().is_none_or(|e| e != "po") {
            continue;
        }
        let Some(language) = find(code) else { continue };
        let Ok(source) = std::fs::read_to_string(&path) else {
            continue;
        };
        let read = po::parse(&source);
        if !read.errors.is_empty() {
            problems.push((name.to_string_lossy().into_owned(), read.errors.clone()));
        }
        let live = read.entries.iter().filter(|e| !e.obsolete).count();
        let done = read.entries.iter().filter(|e| e.translated()).count();
        let percent = (done * 100).checked_div(live).and_then(|p| u32::try_from(p).ok());
        own.insert(
            language.code,
            Own {
                texts: read.packed(true),
                percent: percent.unwrap_or(0),
            },
        );
    }
    *OWN.write().unwrap_or_else(PoisonError::into_inner) = own;
    crate::texts::forget();
    problems
}

/// Whether there are any such files.
pub fn any() -> bool {
    !OWN.read().unwrap_or_else(PoisonError::into_inner).is_empty()
}

pub(crate) fn percent(language: &Language) -> Option<u32> {
    let own = OWN.read().unwrap_or_else(PoisonError::into_inner);
    own.get(language.code).map(|o| o.percent)
}

pub(crate) fn with_texts<T>(language: &Language, read: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    let own = OWN.read().unwrap_or_else(PoisonError::into_inner);
    read(&own.get(language.code)?.texts)
}

pub fn show_missing(how: Missing) {
    MISSING.store(how as u8, Ordering::Relaxed);
}

pub fn marking() -> bool {
    MISSING.load(Ordering::Relaxed) == Missing::Marked as u8
}

/// The English text shown where `language` has no translation.
pub fn missing<'a>(language: &str, english: &'a str) -> Cow<'a, str> {
    let how = MISSING.load(Ordering::Relaxed);
    if how == Missing::Pseudo as u8 {
        Cow::Owned(pseudo(english))
    } else if how == Missing::Marked as u8 && language != "en" {
        Cow::Owned(format!("[{english}]"))
    } else {
        Cow::Borrowed(english)
    }
}

/// "[Séttíng···]" for "Setting"; what is between braces stays.
fn pseudo(text: &str) -> String {
    let mut out = String::from("[");
    let mut inside = false;
    let mut letters = 0;
    for c in text.chars() {
        inside = (inside || c == '{') && c != '}';
        letters += usize::from(!inside && c.is_alphabetic());
        out.push(match c {
            _ if inside => c,
            'a' => 'á',
            'e' => 'é',
            'i' => 'í',
            'o' => 'ó',
            'u' => 'ú',
            'A' => 'Á',
            'E' => 'É',
            'I' => 'Í',
            'O' => 'Ó',
            'U' => 'Ú',
            c => c,
        });
    }
    out.push_str(&"·".repeat((letters * 2).div_ceil(5)));
    out.push(']');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Texts;
    use crate::tiers::{self, Tier};

    #[test]
    fn a_translators_file_goes_over_the_built_in_texts() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let entry = |key: &str, text: &str| format!("msgctxt \"core:{key}\"\nmsgid \"x\"\nmsgstr \"{text}\"\n\n");
        std::fs::write(dir.path().join("tr.po"), entry("unit_hour", "saat")).unwrap();
        std::fs::write(
            dir.path().join("fi.po"),
            entry("unit_hour", "t") + &entry("log_started", "") + "msgid \"broken\nmsgstr \"y\"\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("notes.txt"), "").unwrap();

        let before = Texts::new("tr");
        assert_eq!(load(dir.path()), [("fi.po".to_owned(), vec![9])]);
        assert_eq!(before.get("unit_hour", &[]), "sa");
        let tr = Texts::new("tr");
        assert_eq!(tr.get("unit_hour", &[]), "saat");
        assert_ne!(
            tr.get("log_started", &[]),
            "Started",
            "the built-in text stays under it"
        );

        let fi = find("fi").unwrap();
        assert_eq!((tiers::percent(fi), tiers::tier(fi)), (50, Tier::InProgress));
        let texts = Texts::new("fi");
        assert_eq!(texts.get("log_started", &[]), "Started");
        show_missing(Missing::Marked);
        assert_eq!(texts.get("log_started", &[]), "[Started]");
        assert_eq!(texts.get("unit_hour", &[]), "t");
        assert_eq!(Texts::new("en").get("log_started", &[]), "Started");
    }

    #[test]
    fn pseudo_texts_are_longer_and_keep_their_placeholders() {
        assert_eq!(pseudo("Open {name}"), "[Ópén {name}··]");
        show_missing(Missing::Pseudo);
        assert_eq!(
            Texts::new("en").get("log_added", &[&8]),
            "[Áddéd · 8 cónnéctíóns·······]"
        );
    }
}
