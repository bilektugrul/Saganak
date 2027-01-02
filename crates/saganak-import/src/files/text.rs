use super::Link;

/// A link on each line.
pub(super) fn links(text: &str) -> Vec<Link> {
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    lines
        .map(|url| Link {
            url: url.to_owned(),
            ..Link::default()
        })
        .collect()
}
