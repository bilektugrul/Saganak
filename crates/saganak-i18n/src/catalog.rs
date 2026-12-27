//! The translations built into the app, packed by the build script. Only the languages in use are unpacked.

use std::collections::HashMap;
use std::io::Read as _;

use crate::Language;
use crate::plural::Rule;
use crate::po::{FIELD, RECORD};

/// One language's translations as the build script leaves them.
#[derive(Debug)]
pub struct Packed {
    pub code: &'static str,
    texts: &'static [u8],
    /// How many texts of the whole app, Android and the extension included, are translated.
    pub done: u32,
    pub total: u32,
    /// How many of them a machine wrote and nobody has read yet.
    pub machine: u32,
    pub translators: &'static [&'static str],
}

pub static PACKED: &[Packed] = include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));

pub fn packed(code: &str) -> Option<&'static Packed> {
    PACKED.iter().find(|p| p.code == code)
}

type Forms = Box<[Box<str>]>;

#[derive(Debug)]
pub struct Catalog {
    rule: Rule,
    /// The core's texts by key.
    core: HashMap<Box<str>, Forms>,
    /// The interface's texts by context, then by their English.
    ui: HashMap<Box<str>, HashMap<Box<str>, Forms>>,
}

/// Puts invisible marks around the placeholders, so a name or an address keeps its own direction inside a sentence
/// written from right to left.
fn isolate(text: &str) -> String {
    text.replace('{', "\u{2068}{").replace('}', "}\u{2069}")
}

impl Catalog {
    /// The person's own translations of the language, from [`crate::own`].
    pub fn own(language: &Language) -> Option<Self> {
        let rule = Rule::parse(language.plural_forms)?;
        crate::own::with_texts(language, |texts| Self::read(texts, rule, language.rtl))
    }

    pub fn load(language: &Language) -> Option<Self> {
        let mut texts = String::new();
        flate2::read::DeflateDecoder::new(packed(language.code)?.texts)
            .read_to_string(&mut texts)
            .ok()?;
        Self::read(&texts, Rule::parse(language.plural_forms)?, language.rtl)
    }

    fn read(texts: &str, rule: Rule, rtl: bool) -> Option<Self> {
        let mut core = HashMap::new();
        let mut ui: HashMap<Box<str>, HashMap<Box<str>, Forms>> = HashMap::new();
        for record in texts.split_terminator(RECORD) {
            let mut fields = record.split(FIELD);
            let (context, id) = (fields.next()?, fields.next()?);
            let forms = fields.map(|f| if rtl { isolate(f).into() } else { f.into() }).collect();
            if let Some(key) = context.strip_prefix("core:") {
                core.insert(key.into(), forms);
            } else if let Some(context) = context.strip_prefix("desktop:") {
                ui.entry(context.into()).or_default().insert(id.into(), forms);
            }
        }
        Some(Self { rule, core, ui })
    }

    pub fn core(&self, key: &str, count: Option<u64>) -> Option<&str> {
        self.pick(self.core.get(key)?, count)
    }

    pub fn ui(&self, context: &str, english: &str, count: Option<u64>) -> Option<&str> {
        self.pick(self.ui.get(context)?.get(english)?, count)
    }

    /// The form for `count`; the last one for a number that can't be read, such as "12+".
    fn pick<'a>(&self, forms: &'a [Box<str>], count: Option<u64>) -> Option<&'a str> {
        let form = count.map_or(forms.len().checked_sub(1)?, |n| self.rule.form(n));
        forms.get(form).or_else(|| forms.last()).map(AsRef::as_ref)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_texts_and_their_forms() {
        let texts = "core:n\u{1f}one\u{1f}eins\u{1f}viele\u{1e}desktop:Add\u{1f}Open\u{1f}Öffnen\u{1e}";
        let rule = Rule::parse("nplurals=2; plural=(n != 1);").unwrap();
        let catalog = Catalog::read(texts, rule, false).unwrap();
        assert_eq!(catalog.core("n", Some(1)), Some("eins"));
        assert_eq!(catalog.core("n", Some(3)), Some("viele"));
        assert_eq!(catalog.core("n", None), Some("viele"));
        assert_eq!(catalog.ui("Add", "Open", None), Some("Öffnen"));
        assert_eq!(catalog.ui("Edit", "Open", None), None);
        assert_eq!(catalog.core("Open", None), None);
    }

    #[test]
    fn right_to_left_texts_keep_the_direction_of_what_they_name() {
        let texts = "core:n\u{1f}x\u{1f}{ $a1 } abc\u{1e}desktop:Add\u{1f}Open {}\u{1f}abc {}\u{1e}";
        let rule = Rule::parse("nplurals=1; plural=0;").unwrap();
        let catalog = Catalog::read(texts, rule, true).unwrap();
        assert_eq!(catalog.core("n", None), Some("\u{2068}{ $a1 }\u{2069} abc"));
        assert_eq!(catalog.ui("Add", "Open {}", None), Some("abc \u{2068}{}\u{2069}"));
    }

    #[test]
    fn every_catalog_unpacks() {
        for p in PACKED {
            let language = crate::languages::find(p.code).unwrap();
            assert!(Catalog::load(language).is_some(), "{}", p.code);
            assert!(p.done <= p.total && p.machine <= p.done, "{}", p.code);
        }
    }
}
