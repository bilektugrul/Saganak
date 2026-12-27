//! Finding settings: folding Turkish and English text alike, ranking where the words were found and marking them.

use slint::SharedString;

use crate::{SearchEntry, SearchHit};

const MAX_RESULTS: usize = 30;
const MAX_PAGES: usize = 2;
const SNIPPET_LEAD: usize = 24;
/// Tiers above this are for words found only by forgiving a typo.
const TYPO_TIER: u32 = 8;

/// Text lowered and stripped of accents and joining marks, with the original character each folded one came from.
pub(crate) fn fold_mapped(text: &str) -> (Vec<char>, Vec<usize>) {
    let mut folded = Vec::new();
    let mut from = Vec::new();
    for (i, c) in text.chars().enumerate() {
        if matches!(c, '-' | '/' | '.' | '\'' | '’' | '(' | ')' | '\u{307}') {
            continue;
        }
        let base = match c {
            'İ' | 'I' | 'ı' | 'î' | 'í' => Some('i'),
            'ç' | 'Ç' => Some('c'),
            'ğ' | 'Ğ' => Some('g'),
            'ö' | 'Ö' | 'ó' | 'ò' => Some('o'),
            'ş' | 'Ş' => Some('s'),
            'ü' | 'Ü' | 'û' | 'ú' => Some('u'),
            'â' | 'á' | 'à' | 'ä' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' => Some('e'),
            _ => None,
        };
        match base {
            Some(b) => {
                folded.push(b);
                from.push(i);
            }
            None => {
                for l in c.to_lowercase().filter(|l| *l != '\u{307}') {
                    folded.push(l);
                    from.push(i);
                }
            }
        }
    }
    (folded, from)
}

pub(super) fn fold(text: &str) -> String {
    fold_mapped(text).0.into_iter().collect()
}

fn find(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()] == *needle)
}

/// Optimal string alignment distance, which counts swapping two neighbouring letters as one edit.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

struct Folded {
    title: Vec<char>,
    title_from: Vec<usize>,
    keywords: Vec<char>,
    description: Vec<char>,
    description_from: Vec<usize>,
    page: Vec<char>,
}

fn words(text: &[char]) -> impl Iterator<Item = &[char]> {
    text.split(|c| c.is_whitespace()).filter(|w| !w.is_empty())
}

fn starts_a_word(text: &[char], word: &[char]) -> bool {
    words(text).any(|w| w.starts_with(word))
}

/// The best tier a typed word reaches in an entry, smaller being better, if it's there at all.
fn tier(f: &Folded, word: &[char], forgiving: bool) -> Option<u32> {
    let contains = |t: &[char]| find(t, word).is_some();
    let strict = if f.title.starts_with(word) {
        Some(0)
    } else if starts_a_word(&f.title, word) {
        Some(1)
    } else if contains(&f.title) {
        Some(2)
    } else if starts_a_word(&f.keywords, word) {
        Some(3)
    } else if contains(&f.keywords) {
        Some(4)
    } else if starts_a_word(&f.description, word) {
        Some(5)
    } else if contains(&f.description) {
        Some(6)
    } else if contains(&f.page) {
        Some(7)
    } else {
        None
    };
    if strict.is_some() || !forgiving || word.len() < 4 {
        return strict;
    }
    // A whole word, or its start a letter shorter or longer, within one edit.
    let near = |w: &[char]| {
        distance(word, w) <= 1 || (word.len() - 1..=word.len() + 1).any(|n| n < w.len() && distance(word, &w[..n]) <= 1)
    };
    (words(&f.title).any(near) || words(&f.keywords).any(near)).then_some(TYPO_TIER)
}

/// The title split around the first typed word found in it.
fn marked(title: &str, f: &Folded, query: &[Vec<char>]) -> (String, String, String) {
    let chars: Vec<char> = title.chars().collect();
    for word in query {
        if let Some(at) = find(&f.title, word) {
            let start = f.title_from[at];
            let end = f.title_from[at + word.len() - 1] + 1;
            let part = |r: std::ops::Range<usize>| chars[r].iter().collect::<String>();
            return (part(0..start), part(start..end), part(end..chars.len()));
        }
    }
    (title.to_owned(), String::new(), String::new())
}

/// The description from a little before the first typed word found in it, or from its start.
fn snippet(description: &str, f: &Folded, query: &[Vec<char>]) -> String {
    let chars: Vec<char> = description.chars().collect();
    let at = query
        .iter()
        .find_map(|w| find(&f.description, w))
        .map(|i| f.description_from[i]);
    match at {
        Some(at) if at > SNIPPET_LEAD => {
            let mut begin = at - SNIPPET_LEAD;
            while begin < at && !chars[begin - 1].is_whitespace() {
                begin += 1;
            }
            format!("…{}", chars[begin..].iter().collect::<String>())
        }
        _ => description.to_owned(),
    }
}

/// The settings and pages every typed word leads to, best first, and whether typos had to be forgiven.
pub(crate) fn search(text: &str, entries: &[SearchEntry], pages: &[SharedString]) -> (Vec<SearchHit>, bool) {
    let query: Vec<Vec<char>> = fold(text).split_whitespace().map(|w| w.chars().collect()).collect();
    if query.is_empty() {
        return (Vec::new(), false);
    }
    let folded: Vec<Folded> = entries
        .iter()
        .map(|e| {
            let (title, title_from) = fold_mapped(&e.title);
            let (description, description_from) = fold_mapped(&e.description);
            let page = usize::try_from(e.category)
                .ok()
                .and_then(|i| pages.get(i))
                .map_or_else(Vec::new, |p| fold_mapped(p).0);
            Folded {
                title,
                title_from,
                keywords: fold_mapped(&e.keywords).0,
                description,
                description_from,
                page,
            }
        })
        .collect();
    let mut hits = page_hits(&query, pages);
    let mut fuzzy = false;
    for forgiving in [false, true] {
        let mut ranked: Vec<(u32, usize, usize)> = folded
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let tiers: Option<Vec<u32>> = query.iter().map(|w| tier(f, w, forgiving)).collect();
                tiers.map(|t| (t.iter().sum(), f.title.len(), i))
            })
            .collect();
        if ranked.is_empty() && hits.is_empty() {
            continue;
        }
        ranked.sort_unstable();
        fuzzy = forgiving;
        hits.extend(ranked.into_iter().take(MAX_RESULTS).map(|(_, _, i)| {
            let (e, f) = (&entries[i], &folded[i]);
            let (before, hit, after) = marked(&e.title, f, &query);
            SearchHit {
                category: e.category,
                anchor: e.anchor.clone(),
                reveal: e.reveal.clone(),
                before: before.into(),
                hit: hit.into(),
                after: after.into(),
                snippet: snippet(&e.description, f, &query).into(),
                page: false,
            }
        }));
        break;
    }
    (hits, fuzzy)
}

/// The settings pages whose name has a word starting with each typed word.
fn page_hits(query: &[Vec<char>], pages: &[SharedString]) -> Vec<SearchHit> {
    pages
        .iter()
        .enumerate()
        .filter(|(_, name)| {
            let (name, _) = fold_mapped(name);
            query.iter().all(|w| starts_a_word(&name, w))
        })
        .take(MAX_PAGES)
        .map(|(i, name)| SearchHit {
            category: i32::try_from(i).unwrap_or_default(),
            before: name.clone(),
            page: true,
            ..SearchHit::default()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::settings_page::cat;

    fn entry(category: i32, title: &str, description: &str, keywords: &str) -> SearchEntry {
        SearchEntry {
            category,
            anchor: format!("a-{title}").into(),
            title: title.into(),
            description: description.into(),
            keywords: keywords.into(),
            ..SearchEntry::default()
        }
    }

    fn pages() -> Vec<SharedString> {
        let mut p: Vec<SharedString> = (0..cat::COUNT).map(|i| format!("Sayfa {i}").into()).collect();
        p[cat::DNS as usize] = "DNS".into();
        p[cat::PROXY as usize] = "Vekil sunucu".into();
        p[cat::VIDEO as usize] = "Video Tercihleri".into();
        p[cat::YTDLP as usize] = "yt-dlp".into();
        p[cat::DOWNLOADS as usize] = "İndirmeler".into();
        p
    }

    fn all() -> Vec<SearchEntry> {
        vec![
            entry(
                cat::YTDLP,
                "Sürüm kanalı",
                "Sağanak'ın hangi yt-dlp derlemelerini kuracağı. Bir site çalışmaz olduğunda",
                "yt-dlp channel kanal",
            ),
            entry(cat::YTDLP, "Hangi yt-dlp kullanılsın", "", "yt-dlp path pip"),
            entry(cat::DOWNLOADS, "İndirmeleri sürdür", "", "resume devam"),
            entry(cat::CONNECTION, "HTTP/2 kullan", "", "protocol"),
            entry(cat::PROXY, "Elle", "", "proxy socks vekil manual"),
            entry(cat::DNS, "Sağlayıcı", "", "dns cloudflare provider"),
            entry(cat::DELETING, "Geri Dönüşüm Kutusuna taşı", "", "recycle bin trash çöp"),
            entry(cat::VIDEO, "Altyazılar", "", "subtitle caption srt"),
        ]
    }

    fn titles(q: &str) -> Vec<String> {
        search(q, &all(), &pages())
            .0
            .iter()
            .map(|h| format!("{}{}{}", h.before, h.hit, h.after))
            .collect()
    }

    #[test]
    fn titles_come_before_descriptions_and_marks_the_word() {
        let (hits, fuzzy) = search("hangi", &all(), &pages());
        assert!(!fuzzy);
        assert_eq!(hits[0].hit, "Hangi");
        assert_eq!(hits[0].after, " yt-dlp kullanılsın");
        assert_eq!(format!("{}{}", hits[1].before, hits[1].after), "Sürüm kanalı");
        assert!(hits[1].snippet.starts_with("Sağanak'ın hangi"), "{}", hits[1].snippet);
        let (hits, _) = search("kullanilsin", &all(), &pages());
        assert_eq!(hits[0].hit, "kullanılsın");
    }

    #[test]
    fn folds_turkish_letters_and_joining_marks() {
        assert_eq!(titles("İndir"), ["İndirmeler", "İndirmeleri sürdür"]);
        assert_eq!(titles("INDIR"), titles("indir"));
        assert_eq!(titles("ytdlp"), ["yt-dlp", "Hangi yt-dlp kullanılsın", "Sürüm kanalı"]);
        assert_eq!(titles("http2"), ["HTTP/2 kullan"]);
        assert_eq!(titles("cop"), ["Geri Dönüşüm Kutusuna taşı"]);
        assert_eq!(titles("geri donusum"), ["Geri Dönüşüm Kutusuna taşı"]);
    }

    #[test]
    fn pages_come_first_and_every_word_must_be_found() {
        let (hits, _) = search("dns", &all(), &pages());
        assert!(hits[0].page);
        assert_eq!(hits[0].category, cat::DNS);
        assert_eq!(titles("DNS"), ["DNS", "Sağlayıcı"]);
        assert_eq!(titles("socks cloudflare"), Vec::<String>::new());
        assert_eq!(titles("video altyazi"), ["Altyazılar"]);
        assert_eq!(titles("  "), Vec::<String>::new());
    }

    #[test]
    fn forgives_one_typo_in_longer_words_only() {
        let (hits, fuzzy) = search("proxi", &all(), &pages());
        assert!(fuzzy);
        assert_eq!(hits[0].before, "Elle");
        assert_eq!(titles("altyzı"), ["Altyazılar"]);
        assert!(!search("xqzt", &all(), &pages()).1);
        assert_eq!(search("xqzt", &all(), &pages()).0.len(), 0);
        assert_eq!(search("dnz", &all(), &pages()).0.len(), 0);
    }
}
