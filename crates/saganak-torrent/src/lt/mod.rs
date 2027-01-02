//! The engine itself, on top of libtorrent.

mod actor;
mod check;
mod convert;
mod disk;
mod known;
mod lookup;
mod open;
mod resume;
mod settings;
mod snapshot;
mod told;

pub(crate) use actor::Actor;
pub use convert::level;
pub use resume::forget_map;
pub use settings::{Plan, plan};

#[cfg(test)]
mod tests;
