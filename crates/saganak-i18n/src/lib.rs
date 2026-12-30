//! The languages of the app and the texts the core shows to people.

#![cfg_attr(test, allow(clippy::unwrap_used))]

pub mod catalog;
mod countries;
pub mod languages;
pub mod own;
pub mod plural;
pub mod po;
mod source;
mod texts;
pub mod tiers;

pub use languages::Language;
pub use texts::{Texts, set_language, texts};
