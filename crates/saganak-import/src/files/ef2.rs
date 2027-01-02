//! The list Internet Download Manager exports: each link between `<` and `>` lines, its headers under it.

use super::Link;

pub(super) fn links(text: &str) -> Vec<Link> {
    let mut all = Vec::new();
    let mut open: Option<Link> = None;
    for row in text.lines().map(str::trim) {
        match row {
            "<" => open = Some(Link::default()),
            ">" => all.extend(open.take().filter(|l| !l.url.is_empty())),
            "" => {}
            row => {
                if let Some(link) = &mut open {
                    take(link, row);
                }
            }
        }
    }
    all
}

fn take(link: &mut Link, row: &str) {
    if link.url.is_empty() {
        row.clone_into(&mut link.url);
        return;
    }
    let Some((name, value)) = row.split_once(':') else {
        return;
    };
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    let field = match name.trim().to_ascii_lowercase().as_str() {
        "referer" => &mut link.referer,
        "user-agent" => &mut link.user_agent,
        "filename" => &mut link.name,
        "cookie" => &mut link.cookies,
        _ => return,
    };
    *field = Some(value.to_owned());
}
