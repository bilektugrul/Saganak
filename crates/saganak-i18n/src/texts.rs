use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use crate::languages::{Language, english, negotiate};
use crate::plural::Rule;
use crate::source::{self, Text};

const ENGLISH: &str = include_str!("../ftl/en.ftl");
const TURKISH: &str = include_str!("../ftl/tr.ftl");

static LOADED: Mutex<BTreeMap<&str, Arc<Texts>>> = Mutex::new(BTreeMap::new());
static CURRENT: RwLock<Option<Arc<Texts>>> = RwLock::new(None);

/// Writes everything from now on in the language of `tag`.
pub fn set_language(tag: &str) {
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Some(Texts::new(tag));
}

/// The texts of the app's language; English until one is set.
pub fn texts() -> Arc<Texts> {
    let current = CURRENT.read().unwrap_or_else(PoisonError::into_inner).clone();
    current.unwrap_or_else(|| Texts::new("en"))
}

fn source_of(language: &Language) -> Option<&'static str> {
    match language.code {
        "en" => Some(ENGLISH),
        "tr" => Some(TURKISH),
        _ => None,
    }
}

struct Source {
    texts: HashMap<Box<str>, Text>,
    rule: Rule,
}

impl Source {
    fn load(language: &Language) -> Option<Self> {
        let texts = source::parse(source_of(language)?);
        debug_assert!(texts.is_ok(), "{}: {:?}", language.code, texts.err());
        Some(Self {
            texts: texts.ok()?,
            rule: Rule::parse(language.plural_forms)?,
        })
    }

    fn get(&self, key: &str, args: &[String]) -> Option<String> {
        let pattern = match self.texts.get(key)? {
            Text::Plain(text) => text,
            Text::Counted { by, forms } => {
                let count = args.get(*by).and_then(|a| a.parse().ok());
                forms.get(count.map_or(forms.len() - 1, |n| self.rule.form(n)))?
            }
        };
        Some(source::fill(pattern, args))
    }
}

/// One language's texts; a missing text falls back to the parent language, to English, then to its key.
pub struct Texts {
    language: &'static Language,
    chain: Vec<Source>,
}

impl Texts {
    /// The texts for a language tag such as "tr" or "tr-TR", read once; English for a language without any.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(tag: &str) -> Arc<Self> {
        let language = negotiate([tag], |l| source_of(l).is_some());
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(
            loaded
                .entry(language.code)
                .or_insert_with(|| Arc::new(Self::load(language))),
        )
    }

    fn load(language: &'static Language) -> Self {
        let parent = language.parent.and_then(crate::languages::find);
        let mut chain: Vec<&Language> = vec![language];
        chain.extend(parent);
        if language != english() {
            chain.push(english());
        }
        Self {
            language,
            chain: chain.into_iter().filter_map(Source::load).collect(),
        }
    }

    pub const fn language(&self) -> &'static str {
        self.language.code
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
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        self.chain
            .iter()
            .find_map(|s| s.get(key, &args))
            .unwrap_or_else(|| key.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn fills_arguments_in_both_languages() {
        let en = Texts::new("en-US");
        assert_eq!(en.get("log_added", &[&8]), "Added · 8 connections");
        let tr = Texts::new("tr_TR");
        assert_eq!((tr.language(), tr.decimal()), ("tr", ','));
        assert_eq!(tr.get("unit_hour", &[]), "sa");
        assert_eq!((en.percent(75), tr.percent(75)), ("75%".into(), "%75".into()));
        assert_eq!(Texts::new("de").get("log_started", &[]), "Started");
        assert_eq!(en.get("no_such_text", &[]), "no_such_text");
    }

    #[test]
    fn counted_texts_follow_the_number() {
        let en = Texts::new("en");
        assert_eq!(en.get("status_downloads", &[&1]), "1 download");
        assert_eq!(en.get("status_downloads", &[&5]), "5 downloads");
        assert_eq!(en.get("snack_deleted", &[&1]), "Deleted 1 download");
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
    fn both_languages_have_the_same_texts() {
        let keys = |s| source::parse(s).unwrap().into_keys().collect::<BTreeSet<_>>();
        assert_eq!(keys(ENGLISH), keys(TURKISH));
    }
}
