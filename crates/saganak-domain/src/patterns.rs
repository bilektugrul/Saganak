use std::sync::LazyLock;

use regex::Regex;

/// Most addresses one pattern may expand to.
pub const MAX_EXPANSION: usize = 5_000;

static PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[(\d+)-(\d+)(?::(\d+))?]|\[([a-zA-Z])-([a-zA-Z])]").expect("valid regex"));

static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\b(?:https?|ftp)://[^\s<>"'`]+"#).expect("valid regex"));

/// Whether the text holds a batch pattern such as `img[001-120].jpg` or `[a-f].bin`.
pub fn has_pattern(text: &str) -> bool {
    PATTERN.is_match(text)
}

/// Every address a batch pattern stands for: `[001-120]` (zero padded), `[1-9:2]` (with a step), `[a-f]`. Several
/// patterns expand to their product, at most [`MAX_EXPANSION`] addresses.
pub fn expand(text: &str) -> Vec<String> {
    let Some(caps) = PATTERN.captures(text) else {
        return vec![text.to_owned()];
    };
    let whole = caps.get(0).expect("whole match");
    let prefix = &text[..whole.start()];
    let values = match (caps.get(1), caps.get(2)) {
        (Some(from), Some(to)) => numbers(
            from.as_str(),
            to.as_str(),
            caps.get(3).and_then(|s| s.as_str().parse().ok()).unwrap_or(1),
        ),
        _ => letters(&caps[4], &caps[5]),
    };
    let rest = expand(&text[whole.end()..]);
    let mut out = Vec::new();
    for value in &values {
        for tail in &rest {
            out.push(format!("{prefix}{value}{tail}"));
            if out.len() >= MAX_EXPANSION {
                return out;
            }
        }
    }
    out
}

fn numbers(from_text: &str, to_text: &str, step: u64) -> Vec<String> {
    let (Ok(from), Ok(to)) = (from_text.parse::<u64>(), to_text.parse::<u64>()) else {
        return Vec::new();
    };
    let step = usize::try_from(step.max(1)).unwrap_or(usize::MAX);
    let width = if from_text.len() > 1 && from_text.starts_with('0') {
        from_text.len()
    } else {
        0
    };
    let range: Box<dyn Iterator<Item = u64>> = if from <= to {
        Box::new((from..=to).step_by(step))
    } else {
        Box::new((to..=from).rev().step_by(step))
    };
    range.take(MAX_EXPANSION).map(|n| format!("{n:0width$}")).collect()
}

fn letters(from: &str, to: &str) -> Vec<String> {
    let (Some(a), Some(b)) = (from.chars().next(), to.chars().next()) else {
        return Vec::new();
    };
    if a <= b {
        (a..=b).map(String::from).collect()
    } else {
        (b..=a).rev().map(String::from).collect()
    }
}

/// Every address in free text (the clipboard, shared text), without trailing punctuation, each once.
pub fn extract_urls(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for found in URL.find_iter(text) {
        let url = found
            .as_str()
            .trim_end_matches(['.', ',', ')', ';', '!', '?'])
            .to_owned();
        if !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// A web or FTP address that can be downloaded.
pub fn is_download_url(text: &str) -> bool {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    ["http://", "https://", "ftp://"].iter().any(|s| lower.starts_with(s)) && text.len() > 9 && !text.contains(' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_padded_numbers_steps_letters_and_products() {
        assert_eq!(
            expand("x/img[08-10].jpg"),
            ["x/img08.jpg", "x/img09.jpg", "x/img10.jpg"]
        );
        assert_eq!(expand("p[1-5:2]"), ["p1", "p3", "p5"]);
        assert_eq!(expand("[c-a]"), ["c", "b", "a"]);
        assert_eq!(expand("[1-2][a-b]"), ["1a", "1b", "2a", "2b"]);
        assert_eq!(expand("[3-1]"), ["3", "2", "1"]);
        assert_eq!(expand("plain"), ["plain"]);
        assert_eq!(expand("[1-9999][1-9]").len(), MAX_EXPANSION);
        assert!(has_pattern("a[1-2]") && !has_pattern("a[x]"));
    }

    #[test]
    fn extracts_addresses_from_text() {
        let text = "Bak: https://a.com/x.zip, ve (http://b.com/y). Tekrar https://a.com/x.zip!";
        assert_eq!(extract_urls(text), ["https://a.com/x.zip", "http://b.com/y"]);
        assert!(is_download_url(" HTTPS://example.com/a "));
        assert!(!is_download_url("https://a b.com/"));
        assert!(is_download_url("ftp://ftp.example.org/pub/file.iso"));
    }
}
