//! The languages of the app and the texts the core shows to people.

#![cfg_attr(test, allow(clippy::unwrap_used))]

pub mod languages;
pub mod plural;
mod source;
mod texts;

pub use languages::Language;
pub use texts::{Texts, set_language, texts};
