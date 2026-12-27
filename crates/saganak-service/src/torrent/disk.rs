//! Pauses torrents before their disk fills up, and lets them go on once there is room again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::torrent::WaitReason;

use crate::ports::TorrentProblem;
use crate::run::StopReason;
use crate::service::Inner;

const EVERY: Duration = Duration::from_secs(10);
const EVERY_IN_TESTS: Duration = Duration::from_secs(1);
const RESERVE: u64 = 512 * 1024 * 1024;
const ROOM_AGAIN: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskVerdict {
    Ok,
    AlmostFull,
}

pub const fn verdict(free: u64, left_selected: u64, reserve: u64) -> DiskVerdict {
    if free < left_selected.saturating_add(reserve) {
        DiskVerdict::AlmostFull
    } else {
        DiskVerdict::Ok
    }
}

pub(super) fn volume(dir: &Path) -> PathBuf {
    dir.ancestors().last().map_or_else(|| dir.to_owned(), Path::to_owned)
}

impl Inner {
    /// Stops a torrent and keeps why, so its card says the same after a restart.
    pub(crate) fn hold_torrent(&self, id: DownloadId, reason: WaitReason) {
        let known = self
            .repo
            .get(id)
            .and_then(|d| d.torrent?.wait)
            .is_some_and(|w| w == reason);
        let held = self.repo.update(id, |d| {
            if let Some(t) = d.torrent.as_mut() {
                t.wait = Some(reason);
            }
            if !d.status.is_running() {
                d.status = Status::Paused;
            }
        });
        if let Some(run) = self.running(id) {
            run.stop(StopReason::UserPause);
        }
        if let Some(d) = held {
            let key = if reason == WaitReason::DiskGone {
                "log_torrent_disk_gone"
            } else {
                "log_torrent_no_space"
            };
            self.log
                .say(LogLevel::Warn, LogCategory::Storage, Some(&d), key, &[], None);
            if !known && self.settings().torrent_notify_errors {
                let problem = if reason == WaitReason::DiskGone {
                    TorrentProblem::DiskGone
                } else {
                    TorrentProblem::NoSpace
                };
                self.notifier.torrent_error(&d, problem);
            }
        }
    }

    fn check_disks(self: &Arc<Self>) {
        let torrents: Vec<_> = self
            .repo
            .all()
            .into_iter()
            .filter(|d| d.torrent.is_some() && d.status != Status::Completed)
            .collect();
        let mut volumes: HashMap<PathBuf, (u64, Vec<&Download>)> = HashMap::new();
        let mut released = false;
        for d in &torrents {
            let dir = self.storage.local_dir(&d.storage);
            let root = dir.as_deref().map_or_else(
                || PathBuf::from(d.storage.dir_ref.as_deref().unwrap_or_default()),
                volume,
            );
            let wait = d.torrent.as_ref().and_then(|t| t.wait);
            let left = d.total_bytes.unwrap_or(0).saturating_sub(d.downloaded_bytes);
            match wait {
                Some(WaitReason::DiskGone) if dir.is_some() && root.exists() => {
                    released |= self.release_hold(d.id);
                }
                Some(WaitReason::DiskAlmostFull) => {
                    if self
                        .storage
                        .free_space(&d.storage)
                        .is_some_and(|free| free > left.saturating_add(ROOM_AGAIN))
                    {
                        released |= self.release_hold(d.id);
                    }
                }
                _ if d.status.is_running() && d.status != Status::Moving => {
                    let entry = volumes.entry(root).or_insert((0, Vec::new()));
                    entry.0 = entry.0.saturating_add(left);
                    entry.1.push(d);
                }
                _ => {}
            }
        }
        for (root, (left, torrents)) in volumes {
            for d in torrents {
                if self.storage.local_dir(&d.storage).is_some() && !root.exists() {
                    self.hold_torrent(d.id, WaitReason::DiskGone);
                } else if let Some(free) = self.storage.free_space(&d.storage)
                    && verdict(free, left, RESERVE) == DiskVerdict::AlmostFull
                {
                    self.hold_torrent(d.id, WaitReason::DiskAlmostFull);
                }
            }
        }
        if released {
            self.pump();
        }
    }

    fn release_hold(&self, id: DownloadId) -> bool {
        self.repo
            .update(id, |d| {
                if let Some(t) = d.torrent.as_mut() {
                    t.wait = None;
                }
                d.status = Status::Queued;
            })
            .is_some()
    }
}

pub(crate) fn watch_disks(inner: &Arc<Inner>) {
    let every = if inner.platform.loopback_torrents() {
        EVERY_IN_TESTS
    } else {
        EVERY
    };
    let inner = Arc::downgrade(inner);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(every).await;
            let Some(inner) = inner.upgrade() else { break };
            inner.check_disks();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_without_room_for_what_is_left_is_almost_full() {
        assert_eq!(verdict(2_000, 1_000, 500), DiskVerdict::Ok);
        assert_eq!(verdict(1_400, 1_000, 500), DiskVerdict::AlmostFull);
        assert_eq!(verdict(0, 0, 0), DiskVerdict::Ok);
        assert_eq!(verdict(10, u64::MAX, 1), DiskVerdict::AlmostFull);
    }
}
