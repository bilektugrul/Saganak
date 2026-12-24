//! Reading video pages with yt-dlp: what a page holds, its formats, subtitles and chapters.

pub mod choose;
mod error;
mod extractor;
mod model;
pub mod stream;

pub use error::{ExtractError, classify};
pub use extractor::{
    Extractor, JsRuntime, ListEvent, ListStream, ProbeOptions, extra_args, list_args, probe_args, without_usage,
};
pub use model::{
    Chapter, Format, FormatKind, Fragment, LiveStatus, Page, Playlist, PlaylistEntry, Protocol, SubtitleFile,
    SubtitleTrack, VideoInfo, parse, playlist_entry,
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
    "douyin.com",
    "xiaohongshu.com",
    "xhslink.com",
    "kuaishou.com",
    "likee.video",
    "snapchat.com",
    "tumblr.com",
    "weibo.com",
    "weibo.cn",
    "linkedin.com",
    "imgur.com",
    "flickr.com",
    "coub.com",
    "truthsocial.com",
    "gettr.com",
    "parler.com",
    "substack.com",
    "patreon.com",
    "loom.com",
    "sooplive.co.kr",
    "afreecatv.com",
    "bigo.tv",
    "17.live",
    "weverse.io",
    "floatplane.com",
    "dropout.tv",
    "rokfin.com",
    "curiositystream.com",
    "puhutv.com",
    "trtcocuk.net.tr",
    "trtworld.com",
    "bbc.co.uk",
    "bbc.com",
    "itv.com",
    "ardmediathek.de",
    "zdf.de",
    "arte.tv",
    "france.tv",
    "nrk.no",
    "areena.yle.fi",
    "dr.dk",
    "tv2.dk",
    "tver.jp",
    "abema.tv",
    "nhk.or.jp",
    "cnn.com",
    "nbcnews.com",
    "abcnews.go.com",
    "espn.com",
    "ted.com",
    "imdb.com",
    "9now.com.au",
    "iq.com",
    "iqiyi.com",
    "youku.com",
    "wetv.vip",
    "viu.com",
    "tv.naver.com",
    "tv.kakao.com",
    "hotstar.com",
    "sonyliv.com",
    "mxplayer.in",
    "wistia.com",
    "archive.org",
    "dropbox.com",
    "disk.yandex.ru",
    "disk.yandex.com",
    "rutube.ru",
    "dzen.ru",
    "vkvideo.ru",
    "live.vkplay.ru",
];

/// Whether `url` is on a site whose pages are videos, like `YouTube` or Vimeo.
pub fn is_video_site(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = host.split(':').next().unwrap_or_default().to_ascii_lowercase();
    // TikTok serves its video files from its own subdomains too; only these are pages.
    if let Some(sub) = host.strip_suffix(".tiktok.com") {
        return ["www", "m", "vm", "vt"].contains(&sub);
    }
    VIDEO_SITES
        .iter()
        .any(|site| host == *site || host.ends_with(&format!(".{site}")))
}

/// Whether `url` names a list of videos (a playlist, channel or showcase) rather than one video; a video address
/// that also names its playlist counts as the video.
pub fn is_list_url(url: &str) -> bool {
    if !is_video_site(url) {
        return false;
    }
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = path.split_once('/').map_or("", |(_, p)| p).to_ascii_lowercase();
    let has = |key: &str| query.split('&').any(|kv| kv.split('=').next() == Some(key));
    if has("v") || path.starts_with("watch") || path.starts_with("shorts/") {
        return false;
    }
    path.starts_with("playlist")
        || path.starts_with('@')
        || ["channel/", "c/", "user/", "showcase/", "album/"]
            .iter()
            .any(|p| path.starts_with(p))
        || path.contains("/playlist")
        || path.contains("/videos")
        || has("list")
}

#[cfg(test)]
mod site_tests {
    #[test]
    fn tells_lists_from_videos() {
        assert!(super::is_list_url("https://www.youtube.com/playlist?list=PL1"));
        assert!(super::is_list_url("https://www.youtube.com/@channel/videos"));
        assert!(super::is_list_url("https://vimeo.com/showcase/123"));
        assert!(!super::is_list_url("https://www.youtube.com/watch?v=x&list=PL1"));
        assert!(!super::is_list_url("https://youtu.be/x"));
        assert!(!super::is_list_url("https://example.com/playlist"));
    }

    #[test]
    fn knows_video_sites_by_host() {
        assert!(super::is_video_site("https://www.youtube.com/watch?v=x"));
        assert!(super::is_video_site("https://m.facebook.com/reel/1"));
        assert!(super::is_video_site("https://youtu.be/x"));
        assert!(!super::is_video_site("https://notyoutube.com/x"));
        assert!(!super::is_video_site("https://example.com/youtube.com/x"));
        assert!(super::is_video_site("https://www.tiktok.com/@/video/1"));
        assert!(super::is_video_site("https://vm.tiktok.com/ZM1/"));
        assert!(!super::is_video_site(
            "https://v16-webapp-prime.tiktok.com/video/tos/a.mp4"
        ));
    }
}
