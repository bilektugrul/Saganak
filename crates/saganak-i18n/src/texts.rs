use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError, RwLock};

use crate::catalog::Catalog;
use crate::countries::{self, Names};
use crate::languages::{Language, find, negotiate};
use crate::own::missing;
use crate::source::{self, Text};
use crate::tiers::{Tier, tier};

/// The core's English texts; a text that can't be read shows as its key.
static ENGLISH: LazyLock<HashMap<Box<str>, Text>> = LazyLock::new(|| {
    let texts = source::parse(include_str!("../ftl/en.ftl"));
    debug_assert!(texts.is_ok(), "en.ftl: line {:?}", texts.err());
    texts.unwrap_or_default()
});

static LOADED: Mutex<BTreeMap<&str, Arc<Texts>>> = Mutex::new(BTreeMap::new());
static CURRENT: RwLock<Option<Arc<Texts>>> = RwLock::new(None);

/// Writes everything from now on in the language of `tag`.
pub fn set_language(tag: &str) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Some(Texts::new(tag));
}

/// Has every language read again the next time it is asked for.
pub(crate) fn forget() {
    LOADED.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

/// The texts of the app's language; English until one is set.
pub fn texts() -> Arc<Texts> {
    let current = CURRENT.read().unwrap_or_else(PoisonError::into_inner).clone();
    current.unwrap_or_else(|| Texts::new("en"))
}

/// One language's texts; a missing text comes from the parent language, then from English.
pub struct Texts {
    language: &'static Language,
    chain: Vec<Catalog>,
    countries: OnceLock<Names>,
}

impl Texts {
    /// The texts for a language tag such as "tr" or "tr-TR", read once; English for a language the app doesn't offer.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(tag: &str) -> Arc<Self> {
        let language = negotiate([tag], |l| tier(l) != Tier::Hidden);
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        let texts = loaded.entry(language.code).or_insert_with(|| {
            let languages = [Some(language), language.parent.and_then(find)];
            let chain = languages.into_iter().flatten();
            Arc::new(Self {
                language,
                chain: chain
                    .flat_map(|l| [Catalog::own(l), Catalog::load(l)])
                    .flatten()
                    .collect(),
                countries: OnceLock::new(),
            })
        });
        Arc::clone(texts)
    }

    pub const fn language(&self) -> &'static str {
        self.language.code
    }

    /// The language's own name for itself.
    pub const fn name(&self) -> &'static str {
        self.language.native
    }

    /// Whether the language is written from right to left.
    pub const fn rtl(&self) -> bool {
        self.language.rtl
    }

    /// The fonts for its script, best first; empty when the system's own font does.
    pub const fn font(&self) -> &'static str {
        self.language.font
    }

    pub const fn decimal(&self) -> char {
        self.language.decimal
    }

    /// "75%", the way the language writes it.
    pub fn percent(&self, n: u64) -> String {
        self.language.percent.replace("{}", &n.to_string())
    }

    /// The text for `key` with `args` filling `{ $a1 }`, `{ $a2 }`, … in order.
    pub fn get(&self, key: &str, args: &[&dyn Display]) -> String {
        let Some(text) = ENGLISH.get(key) else {
            return key.to_owned();
        };
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let (count, original) = match text {
            Text::Plain(text) => (None, text),
            Text::Counted { by, forms } => {
                let count = args.get(*by).and_then(|a| a.parse().ok());
                (count, &forms[usize::from(count != Some(1))])
            }
        };
        let translated = self.chain.iter().find_map(|c| c.core(key, count));
        let text = translated.map_or_else(|| missing(self.language.code, original), Cow::Borrowed);
        source::fill(&text, &args)
    }

    /// The desktop interface's text `english` of `context`; `count` picks the plural form.
    pub fn ui(&self, context: &str, english: &str, count: Option<u64>) -> Option<&str> {
        self.chain.iter().find_map(|c| c.ui(context, english, count))
    }

    /// A country's place in the alphabetical order of the names and its name, by its two letters.
    pub fn country(&self, code: &str) -> Option<(usize, &str)> {
        let names = self.countries.get_or_init(|| {
            let languages = [Some(self.language.code), self.language.parent, Some("en")];
            let mut names = languages.into_iter().flatten().filter_map(countries::load);
            names.next().unwrap_or_default()
        });
        names.get(code).map(|(place, name)| (*place, name.as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_arguments_in_both_languages() {
        let en = Texts::new("en-US");
        assert_eq!(en.get("log_added", &[&8]), "Added · 8 connections");
        let tr = Texts::new("tr_TR");
        assert_eq!((tr.language(), tr.decimal()), ("tr", ','));
        assert_eq!(tr.get("unit_hour", &[]), "sa");
        assert_eq!((en.percent(75), tr.percent(75)), ("75%".into(), "%75".into()));
        assert_eq!(Texts::new("xx").get("log_started", &[]), "Started");
        assert_eq!(en.get("no_such_text", &[]), "no_such_text");
    }

    #[test]
    fn counted_texts_follow_the_number() {
        let en = Texts::new("en");
        assert_eq!(en.get("status_downloads", &[&1]), "1 download");
        assert_eq!(en.get("status_downloads", &[&5]), "5 downloads");
        assert_eq!(en.get("snack_deleted", &[&1]), "Deleted 1 download");
        assert_eq!(en.get("list_videos", &[&"12+"]), "12+ videos");
        let tr = Texts::new("tr");
        assert_eq!(tr.get("req_accepted", &[&1]), "İstek kabul edildi");
        assert_eq!(tr.get("req_accepted", &[&2]), "2 istek kabul edildi");
    }

    #[test]
    fn a_language_is_read_once() {
        assert!(Arc::ptr_eq(&Texts::new("tr"), &Texts::new("tr-TR")));
    }

    #[test]
    fn the_language_changes_for_everyone() {
        let before = texts();
        set_language("tr");
        assert_eq!(texts().get("unit_hour", &[]), "sa");
        set_language("en");
        assert_eq!(texts().get("unit_hour", &[]), "h");
        assert_eq!(before.language(), "en");
    }

    #[test]
    fn counted_texts_have_two_english_forms() {
        for (key, text) in &*ENGLISH {
            assert!(
                !matches!(text, Text::Counted { forms, .. } if forms.len() != 2),
                "{key}"
            );
        }
    }
}
