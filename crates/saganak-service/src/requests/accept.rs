//! Turns accepted requests into downloads with the app's default settings.

use std::cell::LazyCell;

use saganak_domain::checksum::{Checksum, ChecksumType};
use saganak_domain::download::{Download, Status, StorageKind, StorageTarget};
use saganak_domain::output::Container;
use saganak_domain::request::RequestOptions;
use saganak_domain::requests::{RequestId, RequestState};
use saganak_domain::settings::Settings;
use saganak_domain::{agents, files};
use saganak_engine::now_ms;
use saganak_ipc::{AddMessage, Item};

use crate::service::{DownloadService, lock};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AcceptQueue {
    /// The one new downloads go to.
    #[default]
    Default,
    Main,
    Named(String),
}

/// What the person chose while accepting; the settings decide the rest.
#[derive(Clone, Debug, Default)]
pub struct AcceptHow {
    pub paused: bool,
    pub queue: AcceptQueue,
    pub folder: Option<(StorageKind, Option<String>)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accepted {
    pub accepted: usize,
    /// Those left waiting, as they need a choice first.
    pub choose: Vec<RequestId>,
}

/// What this device can make and the defaults of a new download.
struct Defaults<'a> {
    settings: &'a Settings,
    user_agent: &'a str,
    /// `None` without a way to convert files.
    containers: Option<&'a [Container]>,
    how: &'a AcceptHow,
    now: i64,
}

fn nonblank(text: Option<&String>) -> Option<String> {
    text.map(|t| t.trim()).filter(|t| !t.is_empty()).map(str::to_owned)
}

impl Defaults<'_> {
    fn queue(&self) -> Option<String> {
        let name = match &self.how.queue {
            AcceptQueue::Default => self.settings.default_queue.as_ref(),
            AcceptQueue::Main => None,
            AcceptQueue::Named(name) => Some(name),
        };
        name.filter(|n| self.settings.queues.iter().any(|q| q.name == **n))
            .cloned()
    }

    fn download(&self, item: &Item, add: &AddMessage) -> Download {
        let s = self.settings;
        let given = nonblank(item.file_name.as_ref());
        let name = given.clone().or_else(|| files::from_url(&item.url)).unwrap_or_default();
        let mut d = Download::new(item.url.clone(), String::new(), self.now);
        d.output = item.output.clone().unwrap_or_default();
        if d.output
            .container
            .is_some_and(|c| !self.containers.is_some_and(|all| all.contains(&c)))
        {
            d.output.container = None;
            d.output.audio_bitrate = None;
        }
        d.file_name = d.output.file_name(&files::sanitize(&name, "download"));
        d.user_named = given.is_some();
        d.connections = s.default_connections.clamp(1, 32);
        let (kind, dir_ref) = self
            .how
            .folder
            .clone()
            .unwrap_or_else(|| (s.storage_kind, s.storage_dir.clone()));
        d.storage = StorageTarget {
            kind,
            dir_ref,
            sub_dir: None,
            category_subfolder: s.category_subfolders && kind != StorageKind::Vault,
            own_folder: s.own_folders,
        };
        d.options = RequestOptions {
            user_agent: nonblank(item.user_agent.as_ref())
                .or_else(|| nonblank(add.user_agent.as_ref()))
                .or_else(|| Some(self.user_agent.to_owned())),
            referer: nonblank(item.referer.as_ref()),
            cookies: nonblank(item.cookies.as_ref()),
            basic_auth: nonblank(item.basic_auth.as_ref()),
            headers: item.headers.clone(),
            browser_tls: false,
        };
        d.stream = item
            .stream
            .as_ref()
            .map(saganak_ipc::ItemStream::choice)
            .filter(|c| !c.is_default());
        d.page.clone_from(&item.page);
        d.mirrors = d.parse_mirrors(&item.mirrors.join("\n"));
        d.checksum = nonblank(item.checksum.as_ref()).and_then(|expected| {
            Some(Checksum {
                kind: ChecksumType::guess(&expected)?,
                expected,
                actual: None,
            })
        });
        d.queue = self.queue();
        if self.how.paused {
            d.status = Status::Paused;
        }
        d
    }
}

impl DownloadService {
    /// Starts downloading what the waiting requests carry. A request already answered is left out. Writes to the disk.
    pub fn accept_requests(&self, ids: &[RequestId], how: &AcceptHow) -> Accepted {
        let inner = &self.inner;
        let settings = inner.settings();
        let platform = inner.platform.as_ref();
        let has_ffmpeg = platform.ffmpeg().is_some();
        let defaults = Defaults {
            settings: &settings,
            user_agent: settings.effective_user_agent(agents::for_platform(platform.name())),
            containers: has_ffmpeg.then(|| platform.containers()),
            how,
            now: now_ms(),
        };
        let has_ytdlp = LazyCell::new(|| self.ytdlp().is_some());
        let mut out = Accepted::default();
        let mut downloads = Vec::new();
        let mut taken = Vec::new();
        for &id in ids {
            let Some(r) = self.request(id).filter(|r| r.state == RequestState::Waiting) else {
                continue;
            };
            if r.choose {
                out.choose.push(id);
                continue;
            }
            let Some(payload) = inner.request_payload(id) else {
                continue;
            };
            if payload.offer.is_some() || payload.add.items.iter().any(|i| i.page.is_some()) && !*has_ytdlp {
                out.choose.push(id);
                continue;
            }
            if inner.answer_request(id, RequestState::Waiting, RequestState::Accepted) {
                downloads.extend(payload.add.items.iter().map(|i| defaults.download(i, &payload.add)));
                taken.push(id);
            }
        }
        out.accepted = taken.len();
        if taken.is_empty() {
            return out;
        }
        self.enqueue(downloads);
        let mut list = lock(&inner.requests);
        for id in taken {
            if let Err(e) = inner.db.requests().wipe(id) {
                inner.requests_failed(&e);
            }
        }
        inner.reload_requests(&mut list);
        out
    }
}
