//! The list Internet Download Manager exports: each link between `<` and `>` lines, its headers under it.

use super::Link;

pub(super) fn links(text: &str) -> Vec<Link> {
    let mut all = Vec::new();
    let mut open: Option<Link> = None;
    for line in text.lines().map(str::trim) {
        match line {
            "<" => open = Some(Link::default()),
            ">" => all.extend(open.take().filter(|l| !l.url.is_empty())),
            "" => {}
            line => {
                if let Some(link) = &mut open {
                    take(link, line);
                }
            }
        }
    }
    all
}

fn take(link: &mut Link, line: &str) {
    if link.url.is_empty() {
        line.clone_into(&mut link.url);
        return;
    }
    let Some((name, value)) = line.split_once(':') else {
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
