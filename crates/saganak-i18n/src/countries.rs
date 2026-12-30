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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Texts;

    #[test]
    fn every_country_has_a_name_in_every_language() {
        let codes = include_str!("../../saganak-net/data/codes.txt");
        for (language, _) in PACKED {
            let names = load(language).unwrap();
            assert_eq!(names.len(), 250, "{language}");
            for code in codes.split(' ') {
                assert!(
                    names.get(code).is_some_and(|(_, name)| !name.is_empty()),
                    "{language}: {code}"
                );
            }
        }
    }

    #[test]
    fn names_come_in_the_languages_own_order() {
        let tr = Texts::new("tr");
        assert_eq!(tr.country("DE").map(|(_, name)| name), Some("Almanya"));
        let place = |code| tr.country(code).unwrap().0;
        let sorted = ["DE", "GI", "CN", "DK"].map(place);
        assert!(sorted.is_sorted(), "Almanya, Cebelitarık, Çin, Danimarka: {sorted:?}");
        assert_eq!(tr.country("ZZ"), None);
        assert_eq!(Texts::new("en").country("DE").map(|(_, name)| name), Some("Germany"));
    }
}
