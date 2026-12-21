//! Finding torrent files by name, and the names that are left out when a torrent is added.

use super::{FilePriority, RelPath, TorrentMeta};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    terms: Vec<String>,
}

impl Query {
    /// Words separated by spaces or `;`; every word must appear in the path, case ignored.
    pub fn parse(s: &str) -> Self {
        Self {
            terms: s
                .split([' ', ';'])
                .filter(|t| !t.is_empty())
                .map(str::to_lowercase)
                .collect(),
        }
    }

    pub fn matches(&self, path: &RelPath) -> bool {
        if self.terms.is_empty() {
            return true;
        }
        let text = path.as_str().to_lowercase();
        self.terms.iter().all(|t| text.contains(t.as_str()))
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
}

/// `*` and `?` patterns, matched against the file's name and against its whole path, case ignored.
pub fn excluded(patterns: &[String], path: &RelPath) -> bool {
    let full = path.as_str().to_lowercase();
    let name = path.file_name().to_lowercase();
    patterns
        .iter()
        .map(|p| p.trim().to_lowercase())
        .filter(|p| !p.is_empty())
        .any(|p| glob(&p, &name) || glob(&p, &full))
}

fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// `Skip` for excluded names and padding files, `Normal` for the rest.
pub fn initial_priorities(meta: &TorrentMeta, excluded_names: &[String]) -> Vec<FilePriority> {
    meta.files
        .iter()
        .map(|f| {
            if f.padding || excluded(excluded_names, &f.path) {
                FilePriority::Skip
            } else {
                FilePriority::Normal
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{InfoHash, TorrentFile};
    use super::*;

    fn path(p: &str) -> RelPath {
        RelPath::from_parts(&[p])
    }

    #[test]
    fn queries() {
        let q = Query::parse("  Season 1;MKV ");
        assert!(!q.is_empty());
        assert!(q.matches(&path("Show/season 1/e01.mkv")));
        assert!(!q.matches(&path("Show/season 2/e02.mkv")));
        assert!(Query::parse(" ; ").matches(&path("anything")));
    }

    #[test]
    fn excluded_names() {
        let patterns = vec![
            "*.txt".to_owned(),
            "sample?.mkv".to_owned(),
            "extras/*".to_owned(),
            " ".to_owned(),
        ];
        let table = [
            ("Film/readme.TXT", true),
            ("Film/sample1.mkv", true),
            ("Film/sample10.mkv", false),
            ("extras/x.mkv", true),
            ("Film/film.mkv", false),
        ];
        for (p, want) in table {
            assert_eq!(excluded(&patterns, &path(p)), want, "{p}");
        }
        assert!(glob("a*b*c", "axxbyyc"));
        assert!(!glob("a*b*c", "axxbyy"));
        assert!(glob("*", ""));
    }

    #[test]
    fn priorities_skip_excluded_and_padding() {
        let file = |p: &str, padding| TorrentFile {
            path: path(p),
            size: 1,
            offset: 0,
            padding,
            attr: None,
        };
        let meta = TorrentMeta {
            hash: InfoHash::v1([2; 20]),
            name: "x".into(),
            total: 3,
            piece_length: 16_384,
            pieces: 1,
            private: false,
            files: vec![file("a.mkv", false), file(".pad/1", true), file("b.nfo", false)],
            trackers: Vec::new(),
            web_seeds: Vec::new(),
            comment: None,
            created_by: None,
            creation_date: None,
            source: None,
        };
        assert_eq!(
            initial_priorities(&meta, &["*.nfo".to_owned()]),
            [FilePriority::Normal, FilePriority::Skip, FilePriority::Skip]
        );
    }
}
