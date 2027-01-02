use std::path::Path;

use saganak_domain::download::{Download, ResumeSupport, Status, StorageTarget};
use saganak_domain::files::{resolve, sanitize};
use saganak_domain::import::{Adopt, App, BorrowedPart, SecretKind};
use saganak_domain::segments::encode_all;
use saganak_engine::now_ms;
use saganak_import::{HttpItem, HttpState, Partial};

use super::plan::{Planned, Ready, Seen, ticked};
use super::{Choices, Folders, Import, Outcome, Part, PlanItem, Why, folders::reachable};
use crate::service::Inner;

/// The folder and the name; no folder where the path comes from another system.
fn split(path: &str) -> (Option<&str>, &str) {
    let (folder, name) = path
        .rfind(['/', '\\'])
        .map_or(("", path), |at| (&path[..=at], &path[at + 1..]));
    let folder = if folder.len() > 1 && !folder.ends_with(":\\") {
        &folder[..folder.len() - 1]
    } else {
        folder
    };
    (Some(folder).filter(|f| !f.is_empty()), name)
}

/// The name it was given, or the one its address suggests.
fn named(item: &HttpItem) -> String {
    match split(&item.path) {
        (_, "") => resolve(None, &item.url, None),
        (_, name) => sanitize(name, "download"),
    }
}

/// The app's partial file when everything it says it wrote is still there.
fn borrowed(partial: &Partial) -> Option<(BorrowedPart, u64)> {
    let written = partial.segments.iter().filter(|s| s.position > s.start);
    let needed = written.map(|s| s.position).max()?;
    let length = std::fs::metadata(&partial.file).ok()?.len();
    let part = BorrowedPart {
        from: partial.file.to_str()?.to_owned(),
        to: None,
        segments: encode_all(&partial.segments),
    };
    let bytes = partial.segments.iter().map(|s| s.position - s.start).sum();
    (length >= needed).then_some((part, bytes))
}

impl Inner {
    pub(super) fn plan_download(
        &self,
        import: &Import,
        index: usize,
        choices: &Choices,
        seen: &Seen,
        folders: &mut Folders<'_>,
    ) -> Planned {
        let item = &import.bundle.downloads[index];
        let planned = self
            .plan_http(import.app(), item, seen, folders)
            .map(|(outcome, mut d)| {
                if choices.secrets.contains(&SecretKind::Cookies) && d.status == Status::Paused {
                    let mut secrets = import.bundle.secrets.iter();
                    let cookies = secrets.find(|s| s.kind == SecretKind::Cookies && s.of == item.key);
                    d.options.cookies = cookies.map(|s| s.value.reveal().to_owned());
                }
                (outcome, d)
            });
        let (outcome, download) = match planned {
            Ok((outcome, d)) => (outcome, Some(d)),
            Err(why) => (Outcome::Skipped(why), None),
        };
        Planned {
            item: PlanItem {
                key: item.key.clone(),
                name: download.as_ref().map_or_else(|| named(item), |d| d.file_name.clone()),
                part: match item.state {
                    HttpState::Unfinished(_) => Part::UnfinishedDownloads,
                    HttpState::Finished | HttpState::MovedAway => Part::FinishedDownloads,
                },
                size: item.size,
                outcome,
                ticked: ticked(outcome, false),
                private: item.private,
                absent: Vec::new(),
            },
            ready: download.map(|download| Ready {
                download,
                #[cfg(feature = "torrent")]
                torrent: None,
            }),
        }
    }

    fn plan_http(
        &self,
        app: App,
        item: &HttpItem,
        seen: &Seen,
        folders: &mut Folders<'_>,
    ) -> Result<(Outcome, Download), Why> {
        let (folder, name) = split(&item.path);
        let folder = folder.map(|f| folders.here(f)).filter(|f| Path::new(f).is_absolute());
        let settings = self.settings();
        let storage = folder.as_ref().map_or_else(
            || StorageTarget {
                kind: settings.storage_kind,
                dir_ref: settings.storage_dir.clone(),
                ..StorageTarget::default()
            },
            |dir| StorageTarget::folder(dir),
        );
        if seen.downloads_from(&item.url, storage.dir_ref.as_deref().unwrap_or_default()) {
            return Err(Why::Listed);
        }
        let now = now_ms();
        let named = named(item);
        let mut d = Download::new(item.url.clone(), named, item.added.unwrap_or(now));
        d.user_named = !name.is_empty();
        d.final_url.clone_from(&item.final_url);
        d.total_bytes = item.size;
        d.connections = item.connections.unwrap_or(settings.default_connections).clamp(1, 32);
        d.speed_limit = item.speed_limit;
        d.options = item.options.clone();
        d.mirrors.clone_from(&item.mirrors);
        d.checksum.clone_from(&item.checksum);
        d.active_ms = item.active_ms;
        d.storage = storage;
        let HttpState::Unfinished(partial) = &item.state else {
            let file = folder.as_ref().map(|dir| Path::new(dir).join(name));
            let here = matches!(item.state, HttpState::Finished) && file.as_ref().is_some_and(|f| f.is_file());
            if let Some(dir) = folder.as_ref().filter(|dir| !here && !Path::new(dir).is_dir()) {
                folders.miss(dir);
            }
            d.status = Status::Completed;
            d.probed = true;
            d.downloaded_bytes = item.size.unwrap_or(0);
            d.finished_at = Some(item.finished.unwrap_or(d.created_at));
            d.file_ref = file.map(|f| f.to_string_lossy().into_owned());
            d.adopt = Some(Box::new(Adopt {
                app,
                ..Adopt::default()
            }));
            let outcome = if here { Outcome::Finished } else { Outcome::RecordOnly };
            return Ok((outcome, d));
        };
        d.status = Status::Paused;
        if let Some(dir) = folder.as_ref().filter(|dir| {
            let dir = Path::new(dir);
            !dir.is_dir() && !reachable(dir)
        }) {
            folders.miss(dir);
            return Err(Why::NoFolder);
        }
        let Some((part, bytes)) = partial.as_ref().and_then(borrowed) else {
            d.final_url = None;
            return Ok((Outcome::StartsOver, d));
        };
        d.probed = true;
        d.resume_support = ResumeSupport::Supported;
        d.etag.clone_from(&item.etag);
        d.last_modified.clone_from(&item.last_modified);
        d.downloaded_bytes = bytes;
        d.adopt = Some(Box::new(Adopt {
            app,
            part: Some(part),
            ..Adopt::default()
        }));
        let share = bytes.saturating_mul(100) / item.size.unwrap_or(0).max(1);
        Ok((Outcome::Resumes(u8::try_from(share).unwrap_or(100).min(100)), d))
    }
}
