//! The open-source libraries the app ships with and their licenses, as `scripts/third_party.py` writes them.

use std::io::Read as _;

use crate::LibraryItem;

#[derive(serde::Deserialize)]
struct Library {
    name: String,
    version: String,
    license: String,
    url: String,
    /// Which of the texts are its own.
    texts: Vec<usize>,
}

fn all() -> Vec<Library> {
    serde_json::from_str(include_str!("../../assets/third-party.json")).unwrap_or_default()
}

fn texts() -> Option<Vec<String>> {
    let packed: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/licenses"));
    let mut text = String::new();
    flate2::read::DeflateDecoder::new(packed)
        .read_to_string(&mut text)
        .ok()?;
    serde_json::from_str(&text).ok()
}

pub(super) fn listed() -> Vec<LibraryItem> {
    all()
        .into_iter()
        .map(|l| LibraryItem {
            name: l.name.into(),
            version: l.version.into(),
            license: l.license.into(),
            url: l.url.into(),
        })
        .collect()
}

/// The license texts of a library by its place in the list. They are unpacked only when they are asked for.
pub(super) fn license(index: i32) -> String {
    let library = usize::try_from(index).ok().and_then(|i| all().into_iter().nth(i));
    let (Some(library), Some(texts)) = (library, texts()) else {
        return String::new();
    };
    let own: Vec<&str> = library
        .texts
        .iter()
        .filter_map(|i| Some(texts.get(*i)?.as_str()))
        .collect();
    own.join("\n\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_library_has_its_license() {
        let android = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../android/ui/src/commonMain/composeResources/files/third-party"
        );
        let read = |name: &str| std::fs::read_to_string(format!("{android}{name}.json")).unwrap();
        let phone: Vec<Library> = serde_json::from_str(&read("")).unwrap();
        let phone_texts: Vec<String> = serde_json::from_str(&read("-licenses")).unwrap();
        for (libraries, texts) in [(all(), texts().unwrap()), (phone, phone_texts)] {
            assert!(libraries.iter().any(|l| l.name == "libtorrent"));
            for library in libraries {
                let long = |i: &usize| texts.get(*i).is_some_and(|t| t.len() > 200);
                assert!(
                    !library.texts.is_empty() && library.texts.iter().all(long),
                    "{} has no text",
                    library.name
                );
            }
        }
    }

    #[test]
    fn a_license_is_found_by_its_place_in_the_list() {
        let place = |name: &str| i32::try_from(listed().iter().position(|l| l.name == name).unwrap()).unwrap();
        assert!(license(place("libtorrent")).contains("Arvid Norberg"));
        assert!(license(place("Boost")).starts_with("Boost Software License"));
        assert_eq!(license(-1), "");
    }
}
