use std::path::{MAIN_SEPARATOR, Path};

/// A folder that isn't there, and how many entries are in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingFolder {
    /// The highest part of it that is missing.
    pub root: String,
    pub items: usize,
}

/// Finds the other app's folders on this computer, and collects the ones that aren't there.
pub(crate) struct Folders<'a> {
    moved: &'a [(String, String)],
    missing: Vec<MissingFolder>,
}

fn same(a: char, b: char) -> bool {
    let slash = |c: char| c == '/' || c == '\\';
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b) || slash(a) && slash(b)
    } else {
        a == b
    }
}

/// What follows `prefix` in `path`, when it is that folder or in it.
fn after<'p>(path: &'p str, prefix: &str) -> Option<&'p str> {
    let prefix = prefix.trim_end_matches(['/', '\\']);
    let mut rest = path.chars();
    for c in prefix.chars() {
        if !same(rest.next()?, c) {
            return None;
        }
    }
    let rest = rest.as_str();
    (rest.is_empty() || rest.starts_with(['/', '\\'])).then(|| rest.trim_start_matches(['/', '\\']))
}

impl<'a> Folders<'a> {
    pub fn new(moved: &'a [(String, String)]) -> Self {
        Self {
            moved,
            missing: Vec::new(),
        }
    }

    /// Where `path` is now, by what the user said about its folders.
    pub fn here(&self, path: &str) -> String {
        let found = self
            .moved
            .iter()
            .filter_map(|(there, here)| Some((there.len(), here, after(path, there)?)))
            .max_by_key(|(len, ..)| *len);
        match found {
            Some((_, here, "")) => here.clone(),
            Some((_, here, rest)) => {
                let rest = rest.replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR);
                format!("{}{MAIN_SEPARATOR}{rest}", here.trim_end_matches(['/', '\\']))
            }
            None => path.to_owned(),
        }
    }

    /// Notes that an entry's folder isn't there.
    pub fn miss(&mut self, path: &str) {
        let root = Path::new(path)
            .ancestors()
            .take_while(|p| !p.as_os_str().is_empty() && !p.exists())
            .last()
            .map_or_else(|| path.to_owned(), |p| p.to_string_lossy().into_owned());
        match self.missing.iter_mut().find(|m| m.root == root) {
            Some(known) => known.items += 1,
            None => self.missing.push(MissingFolder { root, items: 1 }),
        }
    }

    pub fn missing(self) -> Vec<MissingFolder> {
        self.missing
    }
}

/// Whether a folder can be made at `path`: its drive is there.
pub(crate) fn reachable(path: &Path) -> bool {
    let above = |p: &Path| (cfg!(windows) || p.parent().is_some()) && p.is_dir();
    path.is_absolute() && path.ancestors().skip(1).any(above)
}
