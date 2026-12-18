//! Reading video pages with yt-dlp: what a page holds, its formats, subtitles and chapters.

pub mod choose;
mod error;
mod extractor;
mod model;
pub mod stream;

pub use error::{ExtractError, classify};
pub use extractor::{Extractor, ProbeOptions, extra_args, probe_args};
pub use model::{
    Chapter, Format, FormatKind, Fragment, LiveStatus, Page, Playlist, PlaylistEntry, Protocol, SubtitleFile,
    SubtitleTrack, VideoInfo, parse,
};

/// Sites whose pages are videos rather than files, tried with yt-dlp first.
const VIDEO_SITES: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "youtube-nocookie.com",
    "vimeo.com",
    "twitch.tv",
    "x.com",
    "twitter.com",
    "tiktok.com",
    "facebook.com",
    "fb.watch",
    "instagram.com",
    "dailymotion.com",
    "dai.ly",
    "reddit.com",
    "soundcloud.com",
    "bilibili.com",
    "rumble.com",
    "kick.com",
    "streamable.com",
    "bandcamp.com",
    "nicovideo.jp",
    "vk.com",
    "ok.ru",
    "bitchute.com",
    "odysee.com",
    "mixcloud.com",
    "threads.net",
    "bsky.app",
    "pinterest.com",
    "9gag.com",
];

/// Whether `url` is on a site whose pages are videos, like `YouTube` or Vimeo.
pub fn is_video_site(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = host.split(':').next().unwrap_or_default().to_ascii_lowercase();
    VIDEO_SITES
        .iter()
        .any(|site| host == *site || host.ends_with(&format!(".{site}")))
}

#[cfg(test)]
mod site_tests {
    #[test]
    fn knows_video_sites_by_host() {
        assert!(super::is_video_site("https://www.youtube.com/watch?v=x"));
        assert!(super::is_video_site("https://m.facebook.com/reel/1"));
        assert!(super::is_video_site("https://youtu.be/x"));
        assert!(!super::is_video_site("https://notyoutube.com/x"));
        assert!(!super::is_video_site("https://example.com/youtube.com/x"));
    }
}
