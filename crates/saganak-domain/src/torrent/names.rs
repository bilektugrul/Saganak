//! Keeping a torrent's file names from escaping the download folder or breaking on the file system.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};

use unicode_normalization::UnicodeNormalization;

use super::{RelPath, TorrentFile};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameProblemKind {
    Empty,
    Dot,
    Separator,
    Control,
    Reserved,
    TrailingDotOrSpace,
    Forbidden(char),
    CaseClash { other: String },
    FileFolderClash,
    Absolute,
    TooLongComponent,
    Symlink,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameProblem {
    pub path: String,
    pub kind: NameProblemKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameWarning {
    /// Two names that some file systems take as the same (Turkish dotted and dotless I, ß and ss).
    SuspectClash {
        path: String,
        other: String,
    },
    LongPath {
        path: String,
        length: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameRules {
    pub windows: bool,
    pub case_insensitive: bool,
    /// In bytes.
    pub max_component: usize,
}

impl NameRules {
    pub const fn for_this_system() -> Self {
        Self {
            windows: cfg!(windows),
            case_insensitive: cfg!(any(windows, target_os = "macos", target_os = "android")),
            max_component: 255,
        }
    }
}

const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    if !(3..=5).contains(&stem.len()) {
        return false;
    }
    let upper = stem.to_uppercase();
    if RESERVED.contains(&upper.as_str()) {
        return true;
    }
    let Some(rest) = upper.strip_prefix("COM").or_else(|| upper.strip_prefix("LPT")) else {
        return false;
    };
    let mut chars = rest.chars();
    matches!((chars.next(), chars.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
}

/// # Errors
/// What makes `name` unusable as one part of a path.
pub fn check_component(name: &str, rules: &NameRules) -> Result<(), NameProblemKind> {
    if name.is_empty() {
        return Err(NameProblemKind::Empty);
    }
    if name == "." || name == ".." {
        return Err(NameProblemKind::Dot);
    }
    if name.contains(['/', '\\']) {
        return Err(NameProblemKind::Separator);
    }
    if name.chars().any(char::is_control) {
        return Err(NameProblemKind::Control);
    }
    if name.len() > rules.max_component {
        return Err(NameProblemKind::TooLongComponent);
    }
    if rules.windows {
        if let Some(c) = name
            .chars()
            .find(|c| matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(NameProblemKind::Forbidden(c));
        }
        if name.ends_with(['.', ' ']) {
            return Err(NameProblemKind::TrailingDotOrSpace);
        }
        if is_reserved(name) {
            return Err(NameProblemKind::Reserved);
        }
    }
    Ok(())
}

/// The form two names share when a case-insensitive file system takes them as the same.
pub fn clash_key(name: &str) -> String {
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    name.nfc().flat_map(char::to_lowercase).collect()
}

fn loose_key(strict: &str) -> String {
    let mut out = String::with_capacity(strict.len());
    for c in strict.chars() {
        match c {
            'ı' => out.push('i'),
            '\u{307}' => {}
            'ß' => out.push_str("ss"),
            c => out.push(c),
        }
    }
    out
}

fn fill_key(buf: &mut String, text: &str, rules: &NameRules) {
    buf.clear();
    match (text.is_ascii(), rules.case_insensitive) {
        (true, true) => buf.extend(text.chars().map(|c| c.to_ascii_lowercase())),
        (true, false) => buf.push_str(text),
        (false, true) => buf.extend(text.nfc().flat_map(char::to_lowercase)),
        (false, false) => buf.extend(text.nfc()),
    }
}

/// Checks every file of a torrent in one pass. Names are compared by a 64-bit hash of their key; a match is
/// confirmed on the names themselves before it is reported.
///
/// # Errors
/// The first name that can't be written safely.
pub fn check(files: &[TorrentFile], rules: &NameRules) -> Result<Vec<NameWarning>, NameProblem> {
    let hasher = RandomState::new();
    let mut warnings = Vec::new();
    let mut file_keys: HashMap<u64, usize> = HashMap::with_capacity(files.len());
    let mut folder_keys: HashMap<u64, usize> = HashMap::new();
    let mut loose_keys: HashMap<String, usize> = HashMap::new();
    let mut buf = String::new();
    let mut other_buf = String::new();
    let fail = |path: &RelPath, kind| NameProblem {
        path: path.as_str().to_owned(),
        kind,
    };
    for (i, file) in files.iter().enumerate().filter(|(_, f)| !f.padding) {
        if file.attr.as_deref().is_some_and(|a| a.contains('l')) {
            return Err(fail(&file.path, NameProblemKind::Symlink));
        }
        let text = file.path.as_str();
        if text.starts_with(['/', '\\']) || text.as_bytes().get(1) == Some(&b':') {
            return Err(fail(&file.path, NameProblemKind::Absolute));
        }
        for part in file.path.parts() {
            check_component(part, rules).map_err(|kind| fail(&file.path, kind))?;
        }
        fill_key(&mut buf, text, rules);
        let key_of = |other: usize, out: &mut String| fill_key(out, files[other].path.as_str(), rules);
        let full = hasher.hash_one(buf.as_str());
        if let Some(&other) = folder_keys.get(&full) {
            key_of(other, &mut other_buf);
            if other_buf.starts_with(buf.as_str()) && other_buf.as_bytes().get(buf.len()) == Some(&b'/') {
                return Err(fail(&file.path, NameProblemKind::FileFolderClash));
            }
        }
        let mut prefix = buf.as_str();
        while let Some((parent, _)) = prefix.rsplit_once('/') {
            let h = hasher.hash_one(parent);
            if folder_keys.contains_key(&h) {
                break;
            }
            if let Some(&other) = file_keys.get(&h) {
                key_of(other, &mut other_buf);
                if other_buf == parent {
                    return Err(fail(&file.path, NameProblemKind::FileFolderClash));
                }
            }
            folder_keys.insert(h, i);
            prefix = parent;
        }
        if rules.case_insensitive {
            let suspect = if buf.is_ascii() {
                if loose_keys.is_empty() {
                    None
                } else {
                    loose_keys.get(buf.as_str()).copied()
                }
            } else {
                let loose = loose_key(&buf);
                let found = if loose == buf {
                    None
                } else {
                    file_keys
                        .get(&hasher.hash_one(loose.as_str()))
                        .copied()
                        .filter(|&o| {
                            key_of(o, &mut other_buf);
                            other_buf == loose
                        })
                        .or_else(|| loose_keys.get(&loose).copied())
                };
                loose_keys.entry(loose).or_insert(i);
                found
            };
            if let Some(other) = suspect {
                warnings.push(NameWarning::SuspectClash {
                    path: text.to_owned(),
                    other: files[other].path.as_str().to_owned(),
                });
            }
        }
        if let Some(&other) = file_keys.get(&full) {
            key_of(other, &mut other_buf);
            if other_buf == buf {
                return Err(fail(
                    &file.path,
                    NameProblemKind::CaseClash {
                        other: files[other].path.as_str().to_owned(),
                    },
                ));
            }
        }
        file_keys.insert(full, i);
    }
    Ok(warnings)
}

/// Paths longer than `max` characters once put under `root`; only a warning, the system may still take them.
pub fn long_paths(root: &str, paths: &[Option<RelPath>], max: usize) -> Vec<NameWarning> {
    let base = root.trim_end_matches(['/', '\\']).chars().count() + 1;
    paths
        .iter()
        .flatten()
        .filter_map(|p| {
            let length = base + p.as_str().chars().count();
            (length > max).then(|| NameWarning::LongPath {
                path: p.as_str().to_owned(),
                length,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::{Component, Path};
    use std::time::{Duration, Instant};

    use super::*;

    const WIN: NameRules = NameRules {
        windows: true,
        case_insensitive: true,
        max_component: 255,
    };
    const UNIX: NameRules = NameRules {
        windows: false,
        case_insensitive: false,
        max_component: 255,
    };

    fn file(path: &str) -> TorrentFile {
        TorrentFile {
            path: RelPath::from_parts(&path.split('/').collect::<Vec<_>>()),
            size: 1,
            offset: 0,
            padding: false,
            attr: None,
        }
    }

    #[test]
    fn components() {
        let table: &[(&str, NameRules, Result<(), NameProblemKind>)] = &[
            ("movie.mkv", WIN, Ok(())),
            ("", UNIX, Err(NameProblemKind::Empty)),
            ("..", UNIX, Err(NameProblemKind::Dot)),
            (".", WIN, Err(NameProblemKind::Dot)),
            ("a\\b", UNIX, Err(NameProblemKind::Separator)),
            ("a\u{1}b", UNIX, Err(NameProblemKind::Control)),
            ("a:b", WIN, Err(NameProblemKind::Forbidden(':'))),
            ("a:b", UNIX, Ok(())),
            ("why?", WIN, Err(NameProblemKind::Forbidden('?'))),
            ("name.", WIN, Err(NameProblemKind::TrailingDotOrSpace)),
            ("name ", WIN, Err(NameProblemKind::TrailingDotOrSpace)),
            ("CON", WIN, Err(NameProblemKind::Reserved)),
            ("con.txt", WIN, Err(NameProblemKind::Reserved)),
            ("COM1", WIN, Err(NameProblemKind::Reserved)),
            ("lpt0.log", WIN, Err(NameProblemKind::Reserved)),
            ("COM\u{b9}", WIN, Err(NameProblemKind::Reserved)),
            ("COM10", WIN, Ok(())),
            ("CONSOLE", WIN, Ok(())),
            ("CON", UNIX, Ok(())),
        ];
        for (name, rules, expected) in table {
            assert_eq!(&check_component(name, rules), expected, "{name:?}");
        }
        assert_eq!(
            check_component(&"a".repeat(256), &UNIX),
            Err(NameProblemKind::TooLongComponent)
        );
        assert_eq!(
            check_component(&"ş".repeat(128), &UNIX),
            Err(NameProblemKind::TooLongComponent)
        );
    }

    #[test]
    fn whole_torrents() {
        assert_eq!(check(&[file("a/b.mkv"), file("a/c.srt")], &WIN), Ok(Vec::new()));
        let clash = check(&[file("a/Movie.mkv"), file("a/movie.MKV")], &WIN).expect_err("a clash");
        assert_eq!(
            clash.kind,
            NameProblemKind::CaseClash {
                other: "a/Movie.mkv".into()
            }
        );
        assert_eq!(
            check(&[file("a/Movie.mkv"), file("a/movie.MKV")], &UNIX).map(|w| w.len()),
            Ok(0)
        );
        let folder = check(&[file("a/b"), file("a/b/c.txt")], &UNIX).expect_err("a file and a folder");
        assert_eq!(folder.kind, NameProblemKind::FileFolderClash);
        let folder = check(&[file("a/b/c.txt"), file("a/b")], &UNIX).expect_err("the other order too");
        assert_eq!(folder.kind, NameProblemKind::FileFolderClash);
        assert_eq!(
            check(&[file("../x")], &UNIX).map_err(|p| p.kind),
            Err(NameProblemKind::Dot)
        );
        assert_eq!(
            check(&[file("/etc/x")], &UNIX).map_err(|p| p.kind),
            Err(NameProblemKind::Absolute)
        );
        assert_eq!(
            check(&[file("C:/x")], &UNIX).map_err(|p| p.kind),
            Err(NameProblemKind::Absolute)
        );
        let mut link = file("a/link");
        link.attr = Some("l".into());
        assert_eq!(check(&[link], &UNIX).map_err(|p| p.kind), Err(NameProblemKind::Symlink));
        let mut pad = file(".pad/1");
        pad.padding = true;
        pad.attr = Some("p".into());
        assert_eq!(check(&[pad, file("a/b")], &WIN), Ok(Vec::new()));
        let mut exec = file("a/run.sh");
        exec.attr = Some("x".into());
        assert_eq!(check(&[exec], &UNIX), Ok(Vec::new()));
        let turkish = check(&[file("d/İSTANBUL.txt"), file("d/istanbul.txt")], &WIN).expect("only a warning");
        assert!(
            matches!(turkish.as_slice(), [NameWarning::SuspectClash { .. }]),
            "{turkish:?}"
        );
        let german = check(&[file("d/Straße"), file("d/STRASSE")], &WIN).expect("only a warning");
        assert_eq!(german.len(), 1);
        let nfc = check(&[file("d/caf\u{e9}"), file("d/cafe\u{301}")], &UNIX).expect_err("the same name");
        assert!(matches!(nfc.kind, NameProblemKind::CaseClash { .. }));
    }

    #[test]
    fn accepted_paths_stay_under_the_root() {
        let parts = ["a", "..", ".", "b c", "x:y", "CON", "", "ok.txt", "d/e", "f\\g", "h "];
        let mut seed: u32 = 7;
        for _ in 0..3000 {
            let mut path = Vec::new();
            for _ in 0..=seed % 4 {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                path.push(parts[seed as usize % parts.len()]);
            }
            let f = TorrentFile {
                path: RelPath::from_parts(&path),
                ..file("x")
            };
            for rules in [WIN, UNIX] {
                if check(std::slice::from_ref(&f), &rules).is_ok() {
                    let joined = Path::new("root").join(f.path.as_str());
                    assert!(joined.starts_with("root"), "{joined:?}");
                    assert!(
                        joined.components().all(|c| matches!(c, Component::Normal(_))),
                        "{joined:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn long_paths_are_only_warned_about() {
        let paths = [
            Some(RelPath::from_parts(&["a".repeat(250)])),
            None,
            Some(RelPath::from_parts(&["b"])),
        ];
        let warnings = long_paths("C:\\Downloads\\", &paths, 260);
        assert_eq!(
            warnings,
            [NameWarning::LongPath {
                path: "a".repeat(250),
                length: 263
            }]
        );
    }

    #[test]
    fn a_hundred_thousand_paths_are_checked_quickly() {
        let files: Vec<TorrentFile> = (0..100_000)
            .map(|i| file(&format!("Pack/Season {}/Episode {i:06} - Some Title.mkv", i % 40)))
            .collect();
        let started = Instant::now();
        assert_eq!(check(&files, &WIN).map(|w| w.len()), Ok(0));
        let took = started.elapsed();
        let limit = if cfg!(debug_assertions) { 10_000 } else { 50 };
        assert!(took < Duration::from_millis(limit), "{took:?}");
    }
}
