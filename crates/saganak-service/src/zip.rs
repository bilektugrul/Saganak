//! Downloading only some files of a ZIP on a server: its list is read from the end, the chosen entries are fetched
//! by range and unpacked into a folder named after the archive.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use saganak_domain::download::{Download, Status};
use saganak_domain::files::{self, FileCategory};
use saganak_domain::log::{LogCategory, LogLevel};
use saganak_domain::request::RequestOptions;
use saganak_engine::now_ms;
use saganak_net::DownloadError;
use saganak_net::zip::{self, Unpacker, ZipEntry};
use tokio::sync::watch;

use crate::job::storage_error;
use crate::run::{Active, Run};
use crate::service::{DownloadService, Inner};

/// How far a ZIP download has come, in compressed bytes.
pub(crate) struct ZipProgress {
    pub downloaded: AtomicU64,
    pub total: u64,
}

/// The folder and file name an entry unpacks to; `None` for paths that would leave the folder.
fn place(name: &str) -> Option<(Vec<String>, String)> {
    let mut parts: Vec<String> = Vec::new();
    for part in name.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." || part.contains(':') {
            return None;
        }
        parts.push(files::sanitize(part, "_"));
    }
    let file = parts.pop()?;
    Some((parts, file))
}

async fn closed(network: &mut watch::Receiver<bool>) {
    if network.wait_for(|on| !*on).await.is_err() {
        std::future::pending::<()>().await;
    }
}

impl DownloadService {
    /// The files in the ZIP at `url`; the server must serve ranges.
    pub async fn list_zip(&self, url: &str, options: &RequestOptions) -> Result<Vec<ZipEntry>, DownloadError> {
        let p = self.inner.probe(url, options).await?;
        let total = p.content_length.filter(|_| p.supports_segmentation()).ok_or_else(|| {
            DownloadError::ResumeUnsupported(
                "The server doesn't serve parts of this file, so its contents can't be listed".into(),
            )
        })?;
        let mut options = options.clone();
        if let Some(ua) = &p.user_agent {
            options.user_agent = Some(ua.clone());
        }
        if p.dropped_referer {
            options.referer = None;
        }
        if let Some(referer) = &p.added_referer {
            options.referer = Some(referer.clone());
        }
        options.browser_tls |= p.browser_tls;
        let mut entries = zip::list(&self.inner.client(), &p.final_url, &options, total).await?;
        entries.retain(|e| !e.is_dir());
        Ok(entries)
    }
}

impl Inner {
    pub(crate) async fn run_zip(self: &Arc<Self>, run: &Arc<Run>, d: Download) -> Result<(), DownloadError> {
        let client = self.client();
        let url = d.request_url().to_owned();
        let total_size = d
            .total_bytes
            .ok_or_else(|| DownloadError::ResumeUnsupported("The archive's size is not known".into()))?;
        let picked: Vec<ZipEntry> = zip::list(&client, &url, &d.options, total_size)
            .await?
            .into_iter()
            .filter(|e| !e.is_dir() && d.zip_pick.contains(&e.name))
            .collect();
        if picked.is_empty() {
            return Err(DownloadError::Unknown(
                "None of the chosen files are in the archive any more".into(),
            ));
        }
        let progress = Arc::new(ZipProgress {
            downloaded: AtomicU64::new(0),
            total: picked.iter().map(|e| e.compressed).sum(),
        });
        self.log.say(
            LogLevel::Info,
            LogCategory::Connection,
            Some(&d),
            "log_zip_pick",
            &[&picked.len(), &self.log.bytes(progress.total)],
            None,
        );
        run.begin(&d.url, Active::Zip(Arc::clone(&progress)));
        self.set_status(&d, Status::Downloading);
        let (mut network, gate) = self.network_gate(run);
        let ticker = self.live_ticker(run);
        let folder = files::sanitize(files::base_name_of(&d.file_name), "archive");
        let mut first = None;
        let mut unpacked = 0;
        for entry in &picked {
            let Some((dirs, name)) = place(&entry.name) else {
                self.log.say(
                    LogLevel::Warn,
                    LogCategory::Storage,
                    Some(&d),
                    "log_zip_skipped",
                    &[&entry.name],
                    None,
                );
                continue;
            };
            let file_ref = loop {
                let _ = network.wait_for(|on| *on).await;
                let done = self
                    .unpack(run, &d, &client, entry, &folder, &dirs, &name, &progress, &mut network)
                    .await?;
                if let Some(file_ref) = done {
                    break file_ref;
                }
            };
            unpacked += entry.size;
            first.get_or_insert(file_ref);
        }
        drop((ticker, gate));
        self.publish_live(run);
        self.finish_zip(run, &d, &picked, &folder, first.as_deref(), unpacked);
        Ok(())
    }

    fn finish_zip(
        &self,
        run: &Run,
        d: &Download,
        picked: &[ZipEntry],
        folder: &str,
        first: Option<&str>,
        unpacked: u64,
    ) {
        let total: u64 = picked.iter().map(|e| e.compressed).sum();
        run.lock().active = None;
        let active = run.end_session();
        let Some(done) = self.repo.update(d.id, |x| {
            x.status = Status::Completed;
            folder.clone_into(&mut x.file_name);
            x.file_ref = first.map(str::to_owned);
            x.part_ref = None;
            x.total_bytes = Some(total);
            x.downloaded_bytes = total;
            x.active_ms = active;
            x.finished_at = Some(now_ms());
        }) else {
            return;
        };
        let seconds = (active / 1000).max(1);
        self.log.say(
            LogLevel::Info,
            LogCategory::Queue,
            Some(&done),
            "log_zip_done",
            &[&picked.len(), &self.log.bytes(unpacked), &self.log.duration(seconds)],
            None,
        );
        let category = files::category_of_largest(picked.iter().map(|e| (e.name.as_str(), e.size)));
        self.stats
            .file_finished(&done, category.unwrap_or(FileCategory::Other), true);
        self.notifier.completed(&done);
    }

    /// Unpacks one file; `None` when the network rule stopped it, and nothing of it is left.
    #[allow(clippy::too_many_arguments)]
    async fn unpack(
        &self,
        run: &Run,
        d: &Download,
        client: &saganak_net::HttpClient,
        entry: &ZipEntry,
        folder: &str,
        dirs: &[String],
        name: &str,
        progress: &ZipProgress,
        network: &mut watch::Receiver<bool>,
    ) -> Result<Option<String>, DownloadError> {
        let mut target = d.storage.clone();
        let mut sub: Vec<String> = target.sub_dir.iter().cloned().collect();
        sub.push(folder.to_owned());
        sub.extend(dirs.iter().cloned());
        target.sub_dir = Some(sub.join("/"));
        let policy = self.settings().conflict_policy;
        let prepared = self
            .storage
            .prepare(&target, name, policy)
            .map_err(|e| storage_error(&e))?;
        let sink = self
            .storage
            .open_sink(&target, &prepared.file_ref, None)
            .map_err(|e| storage_error(&e))?;
        let mut unpacker = Unpacker::new(entry)?;
        let mut response = zip::open_entry(client, d.request_url(), &d.options, entry).await?;
        let mut position = 0u64;
        let mut write = |bytes: &[u8]| -> Result<(), DownloadError> {
            sink.write_at(position, bytes).map_err(|e| storage_error(&e))?;
            position += bytes.len() as u64;
            Ok(())
        };
        let mut read = 0u64;
        while read < entry.compressed {
            let reply = tokio::select! {
                biased;
                () = closed(network) => None,
                chunk = response.chunk() => Some(chunk?),
            };
            let Some(chunk) = reply else {
                progress.downloaded.fetch_sub(read, Ordering::Relaxed);
                drop(sink);
                let _ = self.storage.delete(&target, &prepared.file_ref);
                return Ok(None);
            };
            let Some(chunk) = chunk else {
                return Err(DownloadError::network(
                    "The archive's reply ended early",
                    saganak_net::NetCause::Closed,
                ));
            };
            let take = chunk
                .len()
                .min(usize::try_from(entry.compressed - read).unwrap_or(usize::MAX));
            read += take as u64;
            for throttle in [&run.throttle, &self.global_throttle] {
                throttle.acquire(take).await;
            }
            progress.downloaded.fetch_add(take as u64, Ordering::Relaxed);
            write(&unpacker.push(&chunk[..take])?)?;
        }
        write(&unpacker.finish()?)?;
        drop(sink);
        let done = self
            .storage
            .finish(&target, &prepared.file_ref, &prepared.name, policy)
            .map_err(|e| storage_error(&e))?;
        Ok(Some(done.file_ref))
    }
}

#[cfg(test)]
mod tests {
    use super::place;

    #[test]
    fn keeps_entries_inside_their_folder() {
        assert_eq!(place("a/b/c.txt"), Some((vec!["a".into(), "b".into()], "c.txt".into())));
        assert_eq!(place("../evil.txt"), None);
        assert_eq!(place("C:/Windows/x"), None);
        assert_eq!(place("./one.txt"), Some((vec![], "one.txt".into())));
    }
}
