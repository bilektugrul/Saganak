//! Gives Slint the interface's texts in the app's language.

use std::borrow::Cow;
use std::sync::Arc;

use saganak_i18n::Texts;
use saganak_i18n::own::missing;
use slint::private_unstable_api::re_exports::SlintContext;

struct Interface(Arc<Texts>);

impl tr::Translator for Interface {
    fn translate<'a>(&'a self, string: &'a str, context: Option<&'a str>) -> Cow<'a, str> {
        let text = self.0.ui(context.unwrap_or_default(), string, None);
        text.map_or_else(|| missing(self.0.language(), string), Cow::Borrowed)
    }

    fn ntranslate<'a>(&'a self, n: u64, singular: &'a str, plural: &'a str, context: Option<&'a str>) -> Cow<'a, str> {
        let text = self.0.ui(context.unwrap_or_default(), singular, Some(n));
        text.map_or_else(
            || missing(self.0.language(), if n == 1 { singular } else { plural }),
            Cow::Borrowed,
        )
    }
}

/// Switches the interface and everything the core writes to the language of `tag`. The interface follows once a
/// window exists.
pub fn select(tag: &str) {
    saganak_i18n::set_language(tag);
    let texts = saganak_i18n::texts();
    if let Some(context) = SlintContext::current() {
        context.set_locale(texts.language());
        context.set_external_translator(Some(Box::new(Interface(texts))));
    }
}
