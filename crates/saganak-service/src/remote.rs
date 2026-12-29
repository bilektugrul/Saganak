//! Answers for the command line and the local network: the download list, commands on downloads and links to download.

use crate::{DownloadService, Hold, RequestPayload};
use saganak_domain::download::{DownloadId, Status};
use saganak_domain::requests::{RequestState, Sender, SenderKind};
use saganak_domain::settings::DeleteMode;
use saganak_ipc::lan::Peer;
use saganak_ipc::{AddMessage, DownloadInfo, Message, Reply};

/// The reply to a list or control message; `None` for the other messages.
pub fn answer(service: &DownloadService, message: &Message, rt: &tokio::runtime::Handle) -> Option<Reply> {
    match message {
        Message::List => Some(Reply {
            downloads: Some(list(service)),
            waiting: Some(
                service
                    .requests()
                    .iter()
                    .filter(|r| r.state == RequestState::Waiting)
                    .count(),
            ),
            ..Reply::ok()
        }),
        Message::Control { action, ids } => Some(control(service, action, ids, rt)),
        _ => None,
    }
}

/// Keeps the links someone on the local network sent with the pairing code until they are accepted here.
pub fn receive(service: &DownloadService, add: AddMessage, peer: &Peer) -> Reply {
    let browser = add.browser.as_deref().map(str::trim).filter(|b| !b.is_empty());
    let sender = Sender {
        kind: SenderKind::Lan,
        key: format!("lan:{}", peer.ip),
        name: browser.map_or_else(
            || saganak_i18n::texts().get("req_from_network", &[&peer.ip]),
            |b| format!("{b} · {}", peer.ip),
        ),
    };
    let payload = RequestPayload {
        add,
        ..RequestPayload::default()
    };
    match service.receive_request(sender, None, payload) {
        Ok(ids) => Reply {
            pending: !service.still_waiting(ids).is_empty(),
            ..Reply::ok()
        },
        Err(e) => Reply::error(&e.to_string()),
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
                rule_waits: d.status == Status::WaitingNetwork && matches!(service.network_hold(d.id), Hold::Rule(_)),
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
