//! Answers for the command line and the remote control: the download list and commands on downloads.

use saganak_domain::download::{DownloadId, Status};
use saganak_domain::settings::DeleteMode;
use saganak_ipc::{DownloadInfo, Message, Reply};
use saganak_service::DownloadService;

/// The reply to a list or control message; `None` for the other messages.
pub fn answer(service: &DownloadService, message: &Message, rt: &tokio::runtime::Handle) -> Option<Reply> {
    match message {
        Message::List => Some(Reply {
            downloads: Some(list(service)),
            ..Reply::ok()
        }),
        Message::Control { action, ids } => Some(control(service, action, ids, rt)),
        _ => None,
    }
}

fn list(service: &DownloadService) -> Vec<DownloadInfo> {
    let live = service.live().borrow().clone();
    service
        .downloads()
        .into_iter()
        .map(|d| {
            let l = live.get(&d.id);
            DownloadInfo {
                id: d.id.0,
                name: d.file_name.clone(),
                url: d.url.clone(),
                status: d.status.as_str().to_owned(),
                downloaded: l.map_or(d.downloaded_bytes, |l| l.downloaded),
                total: l.and_then(|l| l.total).or(d.total_bytes),
                speed: l.filter(|_| d.status == Status::Downloading).map_or(0, |l| l.speed),
            }
        })
        .collect()
}

fn control(service: &DownloadService, action: &str, ids: &[i64], rt: &tokio::runtime::Handle) -> Reply {
    let known: Vec<DownloadId> = service.downloads().iter().map(|d| d.id).collect();
    let ids: Vec<DownloadId> = if ids.is_empty() {
        known
    } else {
        let wanted: Vec<DownloadId> = ids.iter().map(|&i| DownloadId(i)).collect();
        if let Some(missing) = wanted.iter().find(|id| !known.contains(id)) {
            return Reply::error(&format!("no download {missing}"));
        }
        wanted
    };
    match action {
        "pause" => service.pause(&ids),
        "resume" | "retry" => service.resume(&ids),
        "remove" => {
            let service = service.clone();
            rt.spawn(async move { service.delete(&ids, DeleteMode::Record).await });
        }
        _ => return Reply::error("action"),
    }
    Reply::ok()
}
