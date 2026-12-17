//! Finding links in a page's HTML: video and audio for the "download from a page" window, and every downloadable
//! file for the link collector.

use std::sync::LazyLock;

use regex::Regex;
use saganak_domain::files::{self, FileCategory};

static MEDIA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(?:https?:)?(?:\\?/\\?/)?[^\s"'<>()\\]*?\.(?:m3u8|mpd|mp4|webm|m4v|mov|mkv|m4a|mp3|ogg|opus|flac)(?:\?[^\s"'<>\\]*)?"#,
    )
    .unwrap_or_else(|_| unreachable!("the pattern is fixed"))
});

/// The media links in `html`, made absolute against `base`, streams first, without duplicates.
pub fn media_links(html: &str, base: &str) -> Vec<String> {
    let base = url::Url::parse(base).ok();
    let text = html.replace("\\/", "/").replace("&amp;", "&");
    let mut found: Vec<String> = Vec::new();
    for m in MEDIA.find_iter(&text) {
        let raw = m.as_str().trim_start_matches(['=', ':']);
        if raw.len() < 6 || raw.starts_with("data:") {
            continue;
        }
        let absolute = match &base {
            Some(b) => b.join(raw).ok(),
            None => url::Url::parse(raw).ok(),
        };
        let Some(url) = absolute.filter(|u| matches!(u.scheme(), "http" | "https" | "ftp")) else {
            continue;
        };
        let url = url.to_string();
        if !found.contains(&url) {
            found.push(url);
        }
    }
    let stream = |u: &String| {
        let path = std::path::Path::new(u.split('?').next().unwrap_or_default());
        !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("m3u8") || e.eq_ignore_ascii_case("mpd"))
    };
    found.sort_by_key(stream);
    found
}

/// A link found by the link collector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageLink {
    pub url: String,
    /// The file name the address ends in.
    pub name: String,
    pub category: FileCategory,
    /// The link's text in the page, when it had one.
    pub text: Option<String>,
}

static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<(a|img|source|video|audio|link|embed|iframe)\b[^>]*?\b(?:href|src|data-src)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>(?:([^<]{1,200})</a>)?"#)
        .unwrap_or_else(|_| unreachable!("the pattern is fixed"))
});

/// Every downloadable link in `html`: addresses ending in a known file type, made absolute against `base`, in page
/// order and without duplicates. Pages (.html, .php…) and addresses without a file name are left out.
pub fn page_links(html: &str, base: &str) -> Vec<PageLink> {
    let base_url = url::Url::parse(base).ok();
    let text = html.replace("\\/", "/").replace("&amp;", "&");
    let mut found: Vec<PageLink> = Vec::new();
    let mut add = |raw: &str, label: Option<&str>| {
        let raw = raw.trim();
        if raw.is_empty() || raw.starts_with('#') || raw.starts_with("data:") || raw.starts_with("javascript:") {
            return;
        }
        let absolute = match &base_url {
            Some(b) => b.join(raw).ok(),
            None => url::Url::parse(raw).ok(),
        };
        let Some(url) = absolute.filter(|u| matches!(u.scheme(), "http" | "https" | "ftp")) else {
            return;
        };
        let name = url
            .path_segments()
            .and_then(|mut s| s.next_back())
            .map_or_default(percent_decode);
        let category = files::category_of(&name, None);
        let page = matches!(
            files::extension_of(&name).as_str(),
            "" | "html" | "htm" | "php" | "asp" | "aspx" | "jsp" | "cgi"
        );
        if page || category == FileCategory::Other {
            return;
        }
        let url = url.to_string();
        let label = label
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty() && *t != name);
        match found.iter_mut().find(|l| l.url == url) {
            Some(l) if l.text.is_none() => l.text = label,
            Some(_) => {}
            None => found.push(PageLink {
                url,
                name,
                category,
                text: label,
            }),
        }
    };
    for c in ATTRIBUTE.captures_iter(&text) {
        let value = c
            .get(2)
            .or_else(|| c.get(3))
            .or_else(|| c.get(4))
            .map_or("", |m| m.as_str());
        add(value, c.get(5).map(|m| m.as_str()));
    }
    for m in MEDIA.find_iter(&text) {
        add(m.as_str().trim_start_matches(['=', ':']), None);
    }
    found
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(v) = text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_downloadable_links_with_their_text() {
        let html = r##"<a href="/files/setup%20v2.exe">Installer (64-bit)</a>
            <a href='docs/manual.pdf'>Manual</a> <a href="about.html">About</a> <a href="/download">Get</a>
            <img src="https://cdn.example.com/shot.png"> <a href="ftp://mirror.example/pub/disk.iso">ISO</a>
            <a href="/files/setup%20v2.exe">again</a> <a href="#top">Top</a>
            <script>var s = "https:\/\/cdn.example.com\/live\/index.m3u8";</script>"##;
        let links = page_links(html, "https://site.example/downloads/");
        let names: Vec<(&str, FileCategory, Option<&str>)> = links
            .iter()
            .map(|l| (l.name.as_str(), l.category, l.text.as_deref()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("setup v2.exe", FileCategory::App, Some("Installer (64-bit)")),
                ("manual.pdf", FileCategory::Document, Some("Manual")),
                ("shot.png", FileCategory::Image, None),
                ("disk.iso", FileCategory::Archive, Some("ISO")),
                ("index.m3u8", FileCategory::Video, None),
            ]
        );
        assert_eq!(links[1].url, "https://site.example/downloads/docs/manual.pdf");
    }

    #[test]
    fn finds_media_links_in_a_page() {
        let html = r#"<video src="/media/clip.mp4?x=1&amp;y=2"></video>
            <script>var player = {"file":"https:\/\/cdn.example.com\/hls\/master.m3u8","poster":"p.jpg"};</script>
            <a href="//cdn.example.com/song.MP3">song</a> <a href="page.html">no</a>
            <source src='https://cdn.example.com/hls/master.m3u8'>"#;
        let links = media_links(html, "https://site.example/watch/1");
        assert_eq!(
            links,
            vec![
                "https://cdn.example.com/hls/master.m3u8",
                "https://site.example/media/clip.mp4?x=1&y=2",
                "https://cdn.example.com/song.MP3",
            ]
        );
    }
}
