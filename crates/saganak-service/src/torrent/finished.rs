//! Tells the storage about finished torrent files, several at once, so other apps can show them.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Weak;
use std::time::Duration;

use saganak_domain::download::DownloadId;

use crate::service::{Inner, lock};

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
            let done: Vec<PathBuf> = indexes
                .into_iter()
                .filter_map(|i| paths.get(usize::try_from(i).ok()?)?.as_ref())
                .map(|rel| rel.parts().fold(dir.clone(), |p, part| p.join(part)))
                .collect();
            self.storage.files_finished(&done);
        }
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
