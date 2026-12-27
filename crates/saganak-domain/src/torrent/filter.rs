//! Finding torrent files by name, and the names that are left out when a torrent is added.

use regex::{Regex, RegexBuilder};

use super::{FilePriority, RelPath, TorrentMeta};
use crate::files::{FileCategory, category_of, extension_of};

const REGEX_BYTES: usize = 64 * 1024;

/// What a file list is searched for. Every term must fit, case ignored:
///
/// - `word` or `"some words"` somewhere in the path
/// - `ext:mkv,srt`, `type:video`, `size>1.5GB`, `size<10MB`
/// - `*.srt`, `Season [12]/*`, `/top/**/x?.txt`: patterns, see [`Pattern`]
/// - `/s0[1-3]e\d+/`: a regular expression
/// - `-term` or `!term`: files the term doesn't fit
#[derive(Clone, Debug, Default)]
pub struct Query {
    text: String,
    terms: Vec<Term>,
}

impl PartialEq for Query {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Eq for Query {}

#[derive(Clone, Debug)]
struct Term {
    without: bool,
    kind: Kind,
}

#[derive(Clone, Debug)]
enum Kind {
    Text(String),
    Extensions(Vec<String>),
    Types(Vec<FileCategory>),
    Larger(u64),
    Smaller(u64),
    Pattern(Pattern),
    /// `None` when it can't be read, which fits nothing.
    Regex(Option<Regex>),
}

impl Query {
    pub fn parse(s: &str) -> Self {
        let mut terms = Vec::new();
        let mut rest = s;
        loop {
            rest = rest.trim_start_matches([' ', ';']);
            if rest.is_empty() {
                break;
            }
            let (term, after) = next_term(rest);
            terms.extend(term);
            rest = after;
        }
        Self {
            text: s.to_owned(),
            terms,
        }
    }

    pub fn matches(&self, path: &RelPath, size: u64) -> bool {
        if self.terms.is_empty() {
            return true;
        }
        let text = path.as_str().to_lowercase();
        self.terms.iter().all(|t| t.kind.fits(&text, size) != t.without)
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
}

/// The search `text` with its `type:` term changed to `kind`; an empty one takes the term out.
pub fn with_type(text: &str, kind: &str) -> String {
    let mut words: Vec<&str> = text.split(' ').filter(|w| !w.starts_with("type:")).collect();
    while words.last().is_some_and(|w| w.is_empty()) {
        words.pop();
    }
    let term = format!("type:{kind}");
    if !kind.is_empty() {
        words.push(&term);
    }
    words.join(" ")
}

/// The first term of `rest`, which starts with one, and what follows it.
fn next_term(rest: &str) -> (Option<Term>, &str) {
    let end = |s: &str| s.find([' ', ';']).unwrap_or(s.len());
    let without = rest.starts_with(['-', '!']) && end(rest) > 1;
    let body = if without { &rest[1..] } else { rest };
    let term = |kind| Some(Term { without, kind });
    if let Some(quoted) = body.strip_prefix('"') {
        let (text, after) = quoted.split_once('"').unwrap_or((quoted, ""));
        return ((!text.is_empty()).then(|| term(plain(text))).flatten(), after);
    }
    if let Some((regex, after)) = regex_at(body) {
        return (term(Kind::Regex(regex)), after);
    }
    let (word, after) = body.split_at(end(body));
    (term(special(word).unwrap_or_else(|| plain(word))), after)
}

/// `/…/` with a separator or nothing after it, spaces and all.
fn regex_at(body: &str) -> Option<(Option<Regex>, &str)> {
    let inner = body.strip_prefix('/')?;
    let end = inner
        .match_indices('/')
        .map(|(at, _)| at)
        .find(|at| *at > 0 && (inner.len() == at + 1 || inner[at + 1..].starts_with([' ', ';'])))?;
    let regex = RegexBuilder::new(&inner[..end])
        .case_insensitive(true)
        .size_limit(REGEX_BYTES)
        .build();
    Some((regex.ok(), &inner[end + 1..]))
}

fn plain(text: &str) -> Kind {
    if text.contains(['*', '?']) || (text.len() > 1 && text.starts_with('/')) {
        Kind::Pattern(Pattern::new(text))
    } else {
        Kind::Text(text.to_lowercase())
    }
}

/// `None` for an ordinary word, also while a term is still being typed wrong.
fn special(word: &str) -> Option<Kind> {
    let lower = word.to_lowercase();
    if let Some(list) = lower.strip_prefix("ext:") {
        let list: Vec<String> = list
            .split(',')
            .map(|e| e.trim_start_matches(['*', '.']).to_owned())
            .filter(|e| !e.is_empty())
            .collect();
        return (!list.is_empty()).then_some(Kind::Extensions(list));
    }
    if let Some(list) = lower.strip_prefix("type:") {
        let list: Vec<FileCategory> = list.split(',').filter_map(category).collect();
        return (!list.is_empty()).then_some(Kind::Types(list));
    }
    let limit = lower.strip_prefix("size")?;
    let limit = limit.strip_prefix(':').unwrap_or(limit);
    if let Some(size) = limit.strip_prefix('>') {
        bytes(size.trim_start_matches('=')).map(Kind::Larger)
    } else {
        bytes(limit.strip_prefix('<')?.trim_start_matches('=')).map(Kind::Smaller)
    }
}

fn category(name: &str) -> Option<FileCategory> {
    Some(match name.trim_end_matches('s') {
        "video" => FileCategory::Video,
        "audio" | "music" => FileCategory::Music,
        "picture" | "image" => FileCategory::Image,
        "archive" => FileCategory::Archive,
        "document" => FileCategory::Document,
        "app" => FileCategory::App,
        "other" => FileCategory::Other,
        _ => return None,
    })
}

/// `1.5GB`, `700m`, `100` in bytes, in the units the app shows sizes in.
fn bytes(text: &str) -> Option<u64> {
    let unit = text.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ','));
    let number = &text[..text.len() - unit.len()];
    let scale: u64 = match unit.trim_end_matches('b').trim_end_matches('i') {
        "" => 1,
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        "t" => 1 << 40,
        _ => return None,
    };
    let (whole, part) = number.split_once(['.', ',']).unwrap_or((number, ""));
    let whole: u64 = if whole.is_empty() && !part.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let part = part.get(..part.len().min(3))?;
    let thousandths: u64 = format!("{part:0<3}").parse().ok()?;
    Some(whole.saturating_mul(scale).saturating_add(scale / 1000 * thousandths))
}

impl Kind {
    fn fits(&self, path: &str, size: u64) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        match self {
            Self::Text(text) => path.contains(text.as_str()),
            Self::Extensions(list) => list.contains(&extension_of(name)),
            Self::Types(list) => list.contains(&category_of(name, None)),
            Self::Larger(limit) => size > *limit,
            Self::Smaller(limit) => size < *limit,
            Self::Pattern(pattern) => pattern.fits(path),
            Self::Regex(regex) => regex.as_ref().is_some_and(|r| r.is_match(path)),
        }
    }
}

#[derive(Clone, Debug)]
enum Token {
    Is(char),
    /// `?`
    One,
    /// `[12]`, `[a-f]`, `[!x]`
    OneOf {
        not: bool,
        ranges: Vec<(char, char)>,
    },
    /// `*`, within a name
    Many,
    /// `**`, over folders too
    Any,
    /// `**/`: any number of folders, also none
    Folders,
}

/// A file name pattern. Without a `/` it is for the file's name alone; with one it is for its last folders too, and
/// one that starts with `/` for the whole path.
#[derive(Clone, Debug)]
pub struct Pattern {
    tokens: Vec<Token>,
    name_only: bool,
}

impl Pattern {
    pub fn new(text: &str) -> Self {
        let text: Vec<char> = text.trim().to_lowercase().chars().collect();
        let rooted = text.first() == Some(&'/');
        let mut rest = if rooted { &text[1..] } else { &text[..] };
        let name_only = !rooted && !rest.contains(&'/') && !rest.windows(2).any(|w| w == ['*', '*']);
        let mut tokens = Vec::with_capacity(rest.len() + 1);
        if !rooted && !name_only {
            tokens.push(Token::Folders);
        }
        while let Some(first) = rest.first() {
            let (token, len) = match (first, rest) {
                (_, ['*', '*', '/', ..]) if matches!(tokens.last(), None | Some(Token::Is('/') | Token::Folders)) => {
                    (Token::Folders, 3)
                }
                (_, ['*', '*', ..]) => (Token::Any, 2),
                ('*', _) => (Token::Many, 1),
                ('?', _) => (Token::One, 1),
                ('[', _) => class(rest).unwrap_or((Token::Is('['), 1)),
                (c, _) => (Token::Is(*c), 1),
            };
            tokens.push(token);
            rest = &rest[len..];
        }
        Self { tokens, name_only }
    }

    /// `path` in lower case.
    fn fits(&self, path: &str) -> bool {
        if self.name_only {
            glob(&self.tokens, path.rsplit('/').next().unwrap_or(path))
        } else {
            glob(&self.tokens, path)
        }
    }
}

/// The `[…]` at the start and its length; `None` when it isn't closed.
fn class(text: &[char]) -> Option<(Token, usize)> {
    let end = text.iter().skip(2).position(|c| *c == ']')? + 2;
    let not = matches!(text[1], '!' | '^') && end > 2;
    let mut inner = &text[if not { 2 } else { 1 }..end];
    let mut ranges = Vec::new();
    while let [from, rest @ ..] = inner {
        if let ['-', to, after @ ..] = rest {
            ranges.push((*from, *to));
            inner = after;
        } else {
            ranges.push((*from, *from));
            inner = rest;
        }
    }
    Some((Token::OneOf { not, ranges }, end + 1))
}

/// Follows every way the tokens can fit at once, so the time never grows beyond their number times the text's length.
fn glob(tokens: &[Token], text: &str) -> bool {
    let mut at = vec![false; tokens.len() + 1];
    at[0] = true;
    skip_empty(tokens, &mut at, true);
    for c in text.chars() {
        let mut next = vec![false; tokens.len() + 1];
        for (i, token) in tokens.iter().enumerate().filter(|(i, _)| at[*i]) {
            match token {
                Token::Is(x) => next[i + 1] |= *x == c,
                Token::One => next[i + 1] |= c != '/',
                Token::OneOf { not, ranges } => {
                    next[i + 1] |= c != '/' && ranges.iter().any(|(a, b)| (*a..=*b).contains(&c)) != *not;
                }
                Token::Many => next[i] |= c != '/',
                Token::Any | Token::Folders => next[i] = true,
            }
        }
        skip_empty(tokens, &mut next, c == '/');
        at = next;
    }
    at[tokens.len()]
}

fn skip_empty(tokens: &[Token], at: &mut [bool], name_starts: bool) {
    for (i, token) in tokens.iter().enumerate() {
        let may = match token {
            Token::Many | Token::Any => true,
            Token::Folders => name_starts,
            _ => false,
        };
        at[i + 1] |= at[i] && may;
    }
}

fn patterns(texts: &[String]) -> Vec<Pattern> {
    let texts = texts.iter().filter(|p| !p.trim().is_empty());
    texts.map(|p| Pattern::new(p)).collect()
}

/// `Skip` for excluded names and padding files, `Normal` for the rest.
pub fn initial_priorities(meta: &TorrentMeta, excluded_names: &[String]) -> Vec<FilePriority> {
    let left_out = patterns(excluded_names);
    let excluded = |path: &RelPath| {
        let path = path.as_str().to_lowercase();
        left_out.iter().any(|p| p.fits(&path))
    };
    meta.files
        .iter()
        .map(|f| {
            if f.padding || excluded(&f.path) {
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

    fn finds(query: &str, p: &str, size: u64) -> bool {
        Query::parse(query).matches(&path(p), size)
    }

    #[test]
    fn queries() {
        const MB: u64 = 1024 * 1024;
        let table = [
            ("  Season 1;MKV ", "Show/season 1/e01.mkv", true),
            ("  Season 1;MKV ", "Show/season 2/e02.mkv", false),
            (" ; ", "anything", true),
            ("\"season 1\"", "Show/season 1/e.mkv", true),
            ("\"season 1\"", "Show/season/1.mkv", false),
            ("\"season 1", "Show/season 1/e.mkv", true),
            ("ext:mkv,.SRT", "a/b.srt", true),
            ("ext:mkv", "a.mkv/b.srt", false),
            ("ext:", "ext:", true),
            ("type:video", "a.mkv", true),
            ("type:pictures,audio", "a.flac", true),
            ("type:pictures", "a.flac", false),
            ("size>9MB", "a", true),
            ("size>10mb", "a", false),
            ("size<10.5M", "a", true),
            ("size:<=0,5g", "a", true),
            ("-sample", "a/sample.mkv", false),
            ("!sample !\"x y\"", "a/film.mkv", true),
            ("-ext:mkv", "a.mkv", false),
            ("show - 01", "Show - 01.mkv", true),
            ("[1080p]", "Film [1080p].mkv", true),
            ("*.srt", "a/b.srt", true),
            ("/s0[1-3] ?e\\d+/ mkv", "Show/S02 E11.mkv", true),
            ("/s0[1-3] ?e\\d+/ srt", "Show/S02 E11.mkv", false),
            ("/(/", "(", false),
            ("/top/*.mkv", "top/a.mkv", true),
            ("/top/*.mkv", "x/top/a.mkv", false),
        ];
        for (query, p, want) in table {
            assert_eq!(finds(query, p, 10 * MB), want, "{query} in {p}");
        }
        assert!(Query::parse("  ;").is_empty() && !Query::parse("a").is_empty());
        assert_ne!(Query::parse("a"), Query::parse("b"));
    }

    #[test]
    fn the_type_in_a_search_changes() {
        assert_eq!(with_type("", "video"), "type:video");
        assert_eq!(
            with_type("\"a  b\" type:audio ext:mkv ", "video"),
            "\"a  b\" ext:mkv type:video"
        );
        assert_eq!(with_type("a type:audio", ""), "a");
    }

    #[test]
    fn every_text_can_be_searched_for() {
        let bits = [
            "-", "!", "\"", "/", "[", "]", "*", "**", "size>", "ext:", "ş", " ", ";", "a-", "(", "9G",
        ];
        for a in bits {
            for b in bits {
                for c in bits {
                    let text = format!("{a}{b}{c}");
                    let _ = finds(&text, "a/ş.mkv", 1);
                    let _ = Pattern::new(&text).fits("a/ş.mkv");
                }
            }
        }
        let slow = format!("{}b", "*a".repeat(200));
        assert!(!finds(&slow, &"a".repeat(5000), 1));
    }

    #[test]
    fn name_patterns() {
        let table = [
            ("*.txt", "Film/readme.TXT", true),
            ("sample?.mkv", "Film/sample1.mkv", true),
            ("sample?.mkv", "Film/sample10.mkv", false),
            ("extras/*", "extras/x.mkv", true),
            ("extras/*", "Film/extras/x.mkv", true),
            ("extras/*", "extras/a/x.mkv", false),
            ("extras/**", "extras/a/x.mkv", true),
            ("/extras/*", "Film/extras/x.mkv", false),
            ("/a/**/x", "a/x", true),
            ("/a/**/x", "a/b/c/x", true),
            ("/a/**/x", "a/b/cx", false),
            ("s[12].mkv", "s1.mkv", true),
            ("s[!12].mkv", "s1.mkv", false),
            ("s[a-c]", "sB", true),
            ("s[1.mkv", "s[1.mkv", true),
            ("a*b*c", "axxbyyc", true),
            ("a*b*c", "axxbyy", false),
        ];
        for (p, text, want) in table {
            assert_eq!(Pattern::new(p).fits(&text.to_lowercase()), want, "{p} on {text}");
        }
        assert!(patterns(&[" ".to_owned()]).is_empty());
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
