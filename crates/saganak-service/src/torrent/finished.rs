//! Tells the storage about finished torrent files, several at once, so other apps can show them.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Weak;
use std::time::Duration;

use saganak_domain::download::DownloadId;

use crate::events::ServiceEvent;
use crate::service::{DownloadService, Inner, lock};

const EVERY: Duration = Duration::from_secs(5);

impl Inner {
    pub(crate) fn report_finished_files(&self) {
        let mut files: BTreeMap<DownloadId, Vec<u32>> = BTreeMap::new();
        for (id, index) in std::mem::take(&mut *lock(&self.torrent.finished)) {
            files.entry(id).or_default().push(index);
        }
        for (id, indexes) in files {
            let Some(d) = self.repo.get(id) else { continue };
            let Some((dir, paths)) = self.torrent_paths(&d) else {
                continue;
            };
            let mut done: Vec<PathBuf> = Vec::new();
            for i in indexes {
                let Some(rel) = paths.get(i as usize).and_then(Option::as_ref) else {
                    continue;
                };
                let path = rel.parts().fold(dir.clone(), |p, part| p.join(part));
                if lock(&self.torrent.open_when_done).remove(&(id, i)) {
                    let _ = self.events.send(ServiceEvent::OpenFile(path.clone()));
                }
                done.push(path);
            }
            self.storage.files_finished(&done);
        }
    }
}

impl DownloadService {
    /// Whether to open a file as soon as it is finished; forgotten when the app closes.
    pub fn set_open_when_done(&self, id: DownloadId, file: u32, on: bool) {
        let mut marked = lock(&self.inner.torrent.open_when_done);
        if on {
            marked.insert((id, file));
        } else {
            marked.remove(&(id, file));
        }
    }

    pub fn opens_when_done(&self, id: DownloadId, file: u32) -> bool {
        lock(&self.inner.torrent.open_when_done).contains(&(id, file))
    }
}

pub(crate) fn watch_finished(inner: Weak<Inner>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            let Some(inner) = inner.upgrade() else { break };
            inner.report_finished_files();
        }
    });
}
