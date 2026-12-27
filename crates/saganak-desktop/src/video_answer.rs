//! Answers the extension's questions about video pages: their qualities, and downloading one of them.

use saganak_ipc::{Message, Reply, VideoOffer, VideoQuality};
use saganak_service::DownloadService;
use saganak_ytdlp::{ExtractError, Page, VideoInfo};
use tokio::runtime::Handle;

use crate::adding::video::{Choice, choices, error_text};

async fn read(service: &DownloadService, url: &str, cookies: Option<&str>) -> Result<Box<VideoInfo>, ExtractError> {
    let page = match cookies.filter(|c| !c.trim().is_empty()) {
        Some(c) => service.probe_page_with_cookies(url, c).await,
        None => service.probe_page(url, false).await,
    }?;
    match page {
        Page::Video(info) => Ok(info),
        Page::Playlist(_) => Err(ExtractError::Other("playlist".into())),
    }
}

fn offer(info: &VideoInfo, list: &[Choice]) -> VideoOffer {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let duration = info.duration.filter(|d| *d > 0.0).map(|d| d.round() as u64);
    VideoOffer {
        title: info.title.clone(),
        channel: info.channel.clone(),
        duration,
        qualities: list
            .iter()
            .map(|c| VideoQuality {
                label: c.label.clone(),
                ext: c.ext.clone(),
                audio_only: c.source.video.is_empty() || c.source.vcodec.as_deref() == Some("none"),
            })
            .collect(),
    }
}

fn failed(e: &ExtractError, turkish: bool) -> Reply {
    if !matches!(e, ExtractError::Other(m) if m == "playlist") {
        return Reply::error(&error_text(e, turkish));
    }
    Reply::error(if turkish {
        "Bu bir oynatma listesi; Sağanak'ta açın"
    } else {
        "This is a playlist; open it in Sağanak"
    })
}

fn decimal(turkish: bool) -> char {
    if turkish { ',' } else { '.' }
}

/// The qualities of the page at `url`, for the extension's menu.
async fn formats(service: &DownloadService, url: &str, cookies: Option<&str>, turkish: bool) -> Reply {
    if service.ytdlp().is_none() {
        return Reply::error("ytdlp");
    }
    match read(service, url, cookies).await {
        Ok(info) => {
            let list = choices(&info, &service.video_preference(false), turkish, decimal(turkish));
            Reply {
                video: Some(offer(&info, &list)),
                ..Reply::ok()
            }
        }
        Err(e) => failed(&e, turkish),
    }
}

/// Queues the page's quality `quality` as a download.
async fn download(service: &DownloadService, url: &str, quality: usize, cookies: Option<&str>, turkish: bool) -> Reply {
    let info = match read(service, url, cookies).await {
        Ok(info) => info,
        Err(e) => return failed(&e, turkish),
    };
    let list = choices(&info, &service.video_preference(false), turkish, decimal(turkish));
    let Some(choice) = list.into_iter().nth(quality) else {
        return Reply::error("quality");
    };
    let (url, title, cookies) = (url.to_owned(), info.title.clone(), cookies.map(str::to_owned));
    crate::app::later(move |p| p.adding().add_page(&url, &title, choice, cookies));
    Reply::ok()
}

/// The reply to a video message from the extension; `None` for other messages. Waits for yt-dlp on the pipe's
/// own task.
pub fn answer(service: &DownloadService, rt: &Handle, message: &Message, turkish: bool) -> Option<Reply> {
    let work = async {
        match message {
            Message::VideoFormats { url, cookies } => Some(formats(service, url, cookies.as_deref(), turkish).await),
            Message::VideoDownload {
                url, quality, cookies, ..
            } => Some(download(service, url, *quality, cookies.as_deref(), turkish).await),
            _ => None,
        }
    };
    if !matches!(message, Message::VideoFormats { .. } | Message::VideoDownload { .. }) {
        return None;
    }
    tokio::task::block_in_place(|| rt.block_on(work))
}
