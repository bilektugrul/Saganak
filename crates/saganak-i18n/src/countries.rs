//! The countries' names in the languages built into the app, packed by the build script.

use std::collections::HashMap;
use std::io::Read as _;

static PACKED: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/countries.rs"));

/// By the country's two letters, its place in the language's alphabetical order and its name.
pub type Names = HashMap<Box<str>, (usize, Box<str>)>;

pub fn load(language: &str) -> Option<Names> {
    let (_, packed) = PACKED.iter().find(|(code, _)| *code == language)?;
    let mut lines = String::new();
    flate2::read::DeflateDecoder::new(*packed)
        .read_to_string(&mut lines)
        .ok()?;
    let names = lines.lines().filter_map(|l| l.split_once(' ')).enumerate();
    Some(
        names
            .map(|(place, (code, name))| (code.into(), (place, name.into())))
            .collect(),
    )
}
