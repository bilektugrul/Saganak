//! Answers the extension's questions about video pages: their qualities, and what one of them is downloaded with.

use saganak_ipc::message::Item;
use saganak_ipc::{AddMessage, Reply, VideoOffer, VideoQuality};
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

fn failed(e: &ExtractError, turkish: bool) -> String {
    if !matches!(e, ExtractError::Other(m) if m == "playlist") {
        return error_text(e, turkish);
    }
    if turkish {
        "Bu bir oynatma listesi; Sağanak'ta açın".into()
    } else {
        "This is a playlist; open it in Sağanak".into()
    }
}

fn decimal(turkish: bool) -> char {
    if turkish { ',' } else { '.' }
}

/// Waits for yt-dlp on the pipe's own task.
fn wait<T>(rt: &Handle, work: impl Future<Output = T>) -> T {
    tokio::task::block_in_place(|| rt.block_on(work))
}

/// The qualities of the page at `url`, for the extension's menu.
pub fn formats(service: &DownloadService, rt: &Handle, url: &str, cookies: Option<&str>, turkish: bool) -> Reply {
    if service.ytdlp().is_none() {
        return Reply::error("ytdlp");
    }
    match wait(rt, read(service, url, cookies)) {
        Ok(info) => {
            let list = choices(&info, &service.video_preference(false), turkish, decimal(turkish));
            Reply {
                video: Some(offer(&info, &list)),
                ..Reply::ok()
            }
        }
        Err(e) => Reply::error(&failed(&e, turkish)),
    }
}

/// What to add for the page's quality `quality`, or the text of the error.
pub fn choose(
    service: &DownloadService,
    rt: &Handle,
    url: &str,
    quality: usize,
    cookies: Option<&str>,
    turkish: bool,
) -> Result<AddMessage, String> {
    let info = wait(rt, read(service, url, cookies)).map_err(|e| failed(&e, turkish))?;
    let choice = choices(&info, &service.video_preference(false), turkish, decimal(turkish))
        .into_iter()
        .nth(quality)
        .ok_or("quality")?;
    let mut source = choice.source;
    source.subtitles = Vec::new();
    let name = saganak_domain::files::sanitize(&info.title, "video");
    Ok(AddMessage {
        items: vec![Item {
            url: url.to_owned(),
            file_name: Some(format!("{name}.{}", choice.ext)),
            cookies: cookies.map(str::to_owned),
            page: Some(source),
            ..Item::default()
        }],
        title: Some(info.title.clone()),
        ..AddMessage::default()
    })
}
