//! Pauses torrents before their disk fills up, and lets them go on once there is room again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

use saganak_domain::download::{DownloadId, Status};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::torrent::WaitReason;

use crate::run::StopReason;
use crate::service::Inner;

const EVERY: Duration = Duration::from_secs(10);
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

fn volume(dir: &Path) -> PathBuf {
    dir.ancestors().last().map_or_else(|| dir.to_owned(), Path::to_owned)
}

impl Inner {
    /// Stops a torrent and keeps why, so its card says the same after a restart.
    pub(crate) fn hold_torrent(&self, id: DownloadId, reason: WaitReason) {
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
        }
    }

    fn check_disks(self: &Arc<Self>) {
        let torrents: Vec<_> = self
            .repo
            .all()
            .into_iter()
            .filter(|d| d.torrent.is_some() && d.status != Status::Completed)
            .collect();
        let mut volumes: HashMap<PathBuf, (u64, Vec<DownloadId>)> = HashMap::new();
        let mut released = false;
        for d in &torrents {
            let Some(dir) = self.storage.local_dir(&d.storage) else {
                continue;
            };
            let wait = d.torrent.as_ref().and_then(|t| t.wait);
            let left = d.total_bytes.unwrap_or(0).saturating_sub(d.downloaded_bytes);
            match wait {
                Some(WaitReason::DiskGone) if volume(&dir).exists() => {
                    released |= self.release_hold(d.id);
                }
                Some(WaitReason::DiskAlmostFull) => {
                    if saganak_engine::available_space(&dir).is_ok_and(|free| free > left.saturating_add(ROOM_AGAIN)) {
                        released |= self.release_hold(d.id);
                    }
                }
                _ if d.status.is_running() => {
                    let entry = volumes.entry(volume(&dir)).or_insert((0, Vec::new()));
                    entry.0 = entry.0.saturating_add(left);
                    entry.1.push(d.id);
                }
                _ => {}
            }
        }
        for (root, (left, ids)) in volumes {
            if !root.exists() {
                for id in &ids {
                    self.hold_torrent(*id, WaitReason::DiskGone);
                }
                continue;
            }
            let Ok(free) = saganak_engine::available_space(&root) else {
                continue;
            };
            if verdict(free, left, RESERVE) == DiskVerdict::AlmostFull {
                for id in &ids {
                    self.hold_torrent(*id, WaitReason::DiskAlmostFull);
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

pub(crate) fn watch_disks(inner: Weak<Inner>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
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
