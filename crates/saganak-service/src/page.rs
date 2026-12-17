//! Finding the video and audio links in a page's HTML, for the "download from a page" window.

use std::sync::LazyLock;

use regex::Regex;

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

#[cfg(test)]
mod tests {
    use super::*;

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
