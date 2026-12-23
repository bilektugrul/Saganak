//! Torrent changes to the list are saved quietly and announced at most every 250 ms, once per download.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;

use saganak_domain::download::DownloadId;

use crate::service::lock;

pub const EVERY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct Dirty(Mutex<BTreeSet<DownloadId>>);

impl Dirty {
    pub fn mark(&self, id: DownloadId) {
        lock(&self.0).insert(id);
    }

    pub fn take(&self) -> BTreeSet<DownloadId> {
        std::mem::take(&mut *lock(&self.0))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use saganak_domain::download::Download;
    use saganak_domain::network::NetworkState;
    use tokio::sync::watch;

    use crate::{DownloadService, NoNotifier, PathStorage, Platform, ServiceConfig, ServiceEvent};

    struct Quiet(PathBuf);

    impl Platform for Quiet {
        fn ffmpeg(&self) -> Option<PathBuf> {
            None
        }

        fn cache_dir(&self) -> PathBuf {
            self.0.clone()
        }

        fn name(&self) -> &'static str {
            "Windows"
        }
    }

    #[tokio::test]
    async fn many_torrent_changes_make_few_events() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let db = Arc::new(saganak_store::Database::open_in_memory().unwrap());
        let (_network, rx) = watch::channel(NetworkState {
            connected: false,
            unmetered: false,
            kind: None,
        });
        let service = DownloadService::start(ServiceConfig {
            db,
            storage: Arc::new(PathStorage::new(dir.path().join("out"))),
            notifier: Arc::new(NoNotifier),
            platform: Arc::new(Quiet(dir.path().to_owned())),
            network: rx,
            language: "en".into(),
        })
        .unwrap();
        let mut paused = Download::new("magnet:?xt=urn:btih:00", "x", 0);
        paused.status = saganak_domain::download::Status::Paused;
        let id = service.inner.repo.insert(vec![paused])[0].id;
        let mut events = service.subscribe();
        tokio::time::sleep(super::EVERY).await;
        while events.try_recv().is_ok() {}
        for i in 0..100 {
            service.inner.repo.update_quiet(id, |d| d.downloaded_bytes = i + 1);
            service.inner.torrent.dirty.mark(id);
        }
        service.inner.torrent_engine();
        tokio::time::sleep(super::EVERY * 3).await;
        let mut changed = 0;
        while let Ok(event) = events.try_recv() {
            if let ServiceEvent::Changed(d) = event {
                assert_eq!(d.downloaded_bytes, 100);
                changed += 1;
            }
        }
        assert!((1..=3).contains(&changed), "{changed}");
    }
}
