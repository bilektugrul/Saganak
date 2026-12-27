//! Answers what comes through the app's pipe: from the browser extension and from a later copy of the app. What the
//! extension sends to download is kept as a request until the person accepts it.

use saganak_domain::requests::{Sender, SenderKind};
use saganak_ipc::message::{DeviceInfo, PageMessage};
use saganak_ipc::{AddMessage, Message, Reply};
use saganak_service::{DownloadService, RequestPayload};
use tokio::runtime::Handle;

use crate::{app, video_answer};

pub fn answer(service: &DownloadService, rt: &Handle, message: Message, turkish: bool) -> Reply {
    if let Some(reply) = saganak_service::remote::answer(service, &message, rt) {
        return reply;
    }
    let reply = match &message {
        Message::Add(add) => {
            let payload = RequestPayload {
                add: add.clone(),
                ..RequestPayload::default()
            };
            return ask(service, payload, turkish);
        }
        Message::SendTo { device, add } => {
            return match service.send_to_device(device, add.clone()) {
                Ok(_) => Reply {
                    pending: true,
                    ..Reply::ok()
                },
                Err(e) => Reply::error(&e.to_string()),
            };
        }
        Message::OpenPage(page) if page.focus.as_deref() != Some("links") => {
            return ask(service, page_payload(page), turkish);
        }
        Message::VideoFormats { url, cookies } => {
            return video_answer::formats(service, rt, url, cookies.as_deref(), turkish);
        }
        Message::VideoDownload {
            url,
            quality,
            cookies,
            browser,
        } => {
            return match video_answer::choose(service, rt, url, *quality, cookies.as_deref(), turkish) {
                Ok(mut add) => {
                    add.browser.clone_from(browser);
                    let payload = RequestPayload {
                        add,
                        ..RequestPayload::default()
                    };
                    ask(service, payload, turkish)
                }
                Err(e) => Reply::error(&e),
            };
        }
        Message::Ping => ping(service),
        _ => Reply::ok(),
    };
    app::later(move |p| p.handle_message(message));
    reply
}

fn ping(service: &DownloadService) -> Reply {
    let settings = service.settings();
    let accent = crate::theme::accent(settings.accent) & 0x00ff_ffff;
    let devices: Vec<DeviceInfo> = service
        .devices()
        .into_iter()
        .map(|d| DeviceInfo { id: d.id, name: d.name })
        .collect();
    Reply {
        capabilities: crate::capabilities::for_settings(&settings),
        accent: Some(format!("#{accent:06x}")),
        devices: Some(devices).filter(|d| !d.is_empty()),
        ..Reply::ok()
    }
}

fn page_payload(page: &PageMessage) -> RequestPayload {
    RequestPayload {
        add: page.add(),
        page: Some(page.page.clone()),
        clip: page.focus.as_deref() == Some("clip"),
    }
}

fn extension_sender(add: &AddMessage, turkish: bool) -> Sender {
    let browser = add.browser.as_deref().map(str::trim).filter(|b| !b.is_empty());
    Sender {
        kind: SenderKind::Extension,
        key: format!("ext:{}", browser.unwrap_or_default().to_lowercase()),
        name: browser.map_or_else(
            || saganak_i18n::Texts::new(if turkish { "tr" } else { "en" }).get("req_from_browser", &[]),
            str::to_owned,
        ),
    }
}

/// Keeps the request and shows it while it waits; nothing is downloaded before it is accepted, unless the settings
/// accept it at once.
fn ask(service: &DownloadService, payload: RequestPayload, turkish: bool) -> Reply {
    let sender = extension_sender(&payload.add, turkish);
    match service.receive_request(sender, None, payload) {
        Ok(ids) => {
            let ids = service.still_waiting(ids);
            if ids.is_empty() {
                return Reply::ok();
            }
            app::later(move |p| p.request_arrived(&ids));
            Reply {
                pending: true,
                ..Reply::ok()
            }
        }
        Err(e) => Reply::error(&e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use saganak_domain::network::NetworkState;
    use saganak_domain::requests::{RequestKind, RequestState};
    use saganak_service::{PathStorage, ServiceConfig};
    use saganak_store::Database;

    use super::*;

    fn with_service(test: impl FnOnce(&DownloadService, &Handle)) {
        let dir = saganak_tempdir::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let db = Arc::new(Database::open(dir.path().join("saganak.db")).unwrap());
        let (_network, network) = tokio::sync::watch::channel(NetworkState {
            connected: false,
            unmetered: false,
            kind: None,
        });
        let service = DownloadService::start(ServiceConfig {
            db: Arc::clone(&db),
            storage: Arc::new(PathStorage::new(dir.path().join("downloads"))),
            notifier: Arc::new(crate::notifier::TrayNotifier::new(db)),
            platform: Arc::new(crate::platform::DesktopPlatform::new(dir.path().to_path_buf())),
            network,
            language: "en".into(),
        })
        .unwrap();
        test(&service, rt.handle());
        rt.block_on(service.shutdown());
    }

    #[test]
    fn what_the_extension_sends_waits_and_starts_nothing() {
        with_service(|service, rt| {
            let mut add = AddMessage::of_urls(["https://example.com/a.zip".to_owned()]);
            add.browser = Some("Firefox".into());
            add.direct = true;
            let reply = answer(service, rt, Message::Add(add), false);
            assert!(reply.ok && reply.pending);
            assert_eq!(service.downloads().len(), 0);
            let list = service.requests();
            assert_eq!((list.len(), list[0].state), (1, RequestState::Waiting));
            assert_eq!(list[0].sender.key, "ext:firefox");
            assert_eq!(list[0].sender.name, "Firefox");
        });
    }

    #[test]
    fn the_setting_leaves_nothing_waiting() {
        with_service(|service, rt| {
            service.update_settings(|s| s.accept_requests = true);
            let send = |url: &str| {
                let add = AddMessage::of_urls([url.to_owned()]);
                answer(service, rt, Message::Add(add), false)
            };
            let reply = send("https://example.com/a.zip");
            assert!(reply.ok && !reply.pending);
            assert_eq!(service.downloads().len(), 1);
            assert!(send("http://192.168.1.1/a.zip").pending);
            assert_eq!(service.downloads().len(), 1);
        });
    }

    #[test]
    fn a_page_waits_but_its_links_open_the_collector() {
        with_service(|service, rt| {
            let page = |focus: &str| {
                Message::OpenPage(PageMessage {
                    page: "https://example.com/watch".into(),
                    focus: Some(focus.into()),
                    ..PageMessage::default()
                })
            };
            let reply = answer(service, rt, page("links"), false);
            assert!(reply.ok && !reply.pending);
            assert_eq!(service.requests().len(), 0);
            assert!(answer(service, rt, page("clip"), false).pending);
            let list = service.requests();
            assert_eq!((list.len(), list[0].kind, list[0].choose), (1, RequestKind::Page, true));
            assert_eq!(list[0].sender.name, "Browser extension");
            assert!(service.request_payload(list[0].id).is_some_and(|p| p.clip));
        });
    }

    #[test]
    fn a_file_path_is_refused() {
        with_service(|service, rt| {
            let add = AddMessage::of_urls([r"\\host\share\x.torrent".to_owned()]);
            let reply = answer(service, rt, Message::Add(add), false);
            assert_eq!((reply.ok, reply.error.as_deref()), (false, Some("items")));
            assert_eq!(service.requests().len(), 0);
        });
    }

    #[test]
    fn nothing_goes_to_a_device_that_is_not_paired() {
        with_service(|service, rt| {
            let message = Message::SendTo {
                device: "ab12".into(),
                add: AddMessage::of_urls(["https://example.com/a.zip".to_owned()]),
            };
            let reply = answer(service, rt, message, false);
            assert_eq!((reply.ok, reply.error.as_deref()), (false, Some("device")));
            assert_eq!(answer(service, rt, Message::Ping, false).devices, None);
            assert_eq!(service.requests().len(), 0);
        });
    }
}
