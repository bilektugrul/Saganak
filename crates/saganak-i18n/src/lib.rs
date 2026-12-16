//! Texts shown to people, from Fluent files embedded in the program.

use std::fmt::Display;

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource};
use unic_langid::LanguageIdentifier;

const ENGLISH: &str = include_str!("../ftl/en.ftl");
const TURKISH: &str = include_str!("../ftl/tr.ftl");

/// The languages there are texts for, as tags.
pub const LANGUAGES: &[&str] = &["en", "tr"];

/// One language's texts; a missing text falls back to English, then to its key.
pub struct Texts {
    language: &'static str,
    bundle: FluentBundle<FluentResource>,
    english: Option<FluentBundle<FluentResource>>,
}

fn bundle(tag: &str, source: &str) -> FluentBundle<FluentResource> {
    let id: LanguageIdentifier = tag.parse().unwrap_or_default();
    let mut bundle = FluentBundle::new_concurrent(vec![id]);
    bundle.set_use_isolating(false);
    let resource = FluentResource::try_new(source.to_owned()).unwrap_or_else(|(resource, _)| resource);
    let _ = bundle.add_resource(resource);
    bundle
}

impl Texts {
    /// The texts for a language tag such as "tr" or "tr-TR"; English for any other.
    pub fn new(tag: &str) -> Self {
        let primary = tag.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
        if primary == "tr" {
            Self {
                language: "tr",
                bundle: bundle("tr", TURKISH),
                english: Some(bundle("en", ENGLISH)),
            }
        } else {
            Self {
                language: "en",
                bundle: bundle("en", ENGLISH),
                english: None,
            }
        }
    }

    pub const fn language(&self) -> &'static str {
        self.language
    }

    /// The text for `key` with `args` filling `{ $a1 }`, `{ $a2 }`, … in order.
    pub fn get(&self, key: &str, args: &[&dyn Display]) -> String {
        let mut fluent = FluentArgs::new();
        for (i, arg) in args.iter().enumerate() {
            fluent.set(format!("a{}", i + 1), arg.to_string());
        }
        let args = (!args.is_empty()).then_some(&fluent);
        for bundle in std::iter::once(&self.bundle).chain(self.english.as_ref()) {
            if let Some(pattern) = bundle.get_message(key).and_then(|m| m.value()) {
                let mut errors = Vec::new();
                return bundle.format_pattern(pattern, args, &mut errors).into_owned();
            }
        }
        key.to_owned()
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
        assert_eq!(tr.language(), "tr");
        assert_eq!(tr.get("unit_hour", &[]), "sa");
        assert_eq!(Texts::new("de").get("log_started", &[]), "Started");
        assert_eq!(en.get("no_such_text", &[]), "no_such_text");
    }

    #[test]
    fn every_turkish_text_has_an_english_one() {
        let keys = |s: &str| -> Vec<String> {
            s.lines()
                .filter_map(|l| l.split_once(" = ").map(|(k, _)| k.to_owned()))
                .collect()
        };
        assert_eq!(keys(ENGLISH), keys(TURKISH));
    }
}
