//! Reading a playlist or channel entry by entry for the add window: one yt-dlp run per read, its entries passed on
//! in batches. Whoever asked owns the read; dropping or cancelling it ends yt-dlp.

use std::sync::Arc;
use std::time::{Duration, Instant};

use saganak_domain::log::{LogCategory, LogLevel};
use saganak_ytdlp::{ExtractError, ListEvent, PlaylistEntry, VideoInfo};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::pages::{CookieFile, write_cookie_file};
use crate::ports::HelperKind;
use crate::service::{DownloadService, Inner};

/// How many entries one read asks for; one more is asked to tell whether the list goes on.
pub const LIST_STEP: u64 = 1000;
const BATCH: usize = 50;
const BATCH_EVERY: Duration = Duration::from_millis(250);

#[derive(Debug)]
pub enum ListUpdate {
    /// The list's own details, before its first entries.
    List {
        title: String,
        channel: Option<String>,
        count: Option<u64>,
    },
    Entries(Vec<PlaylistEntry>),
    /// The address is a single video, not a list.
    Video(Box<VideoInfo>),
    /// The read is over; `more` when the list goes on after the entries read.
    Done {
        more: bool,
    },
    Failed(ExtractError),
}

/// A list being read. Dropping it, or [`ListRead::cancel`], ends the read and yt-dlp.
pub struct ListRead {
    rx: mpsc::Receiver<ListUpdate>,
    task: JoinHandle<()>,
}

impl ListRead {
    /// The next update; `None` once the read ended or was cancelled.
    pub async fn next(&mut self) -> Option<ListUpdate> {
        self.rx.recv().await
    }

    /// Takes an update if one is waiting, without waiting.
    pub fn try_next(&mut self) -> Option<ListUpdate> {
        self.rx.try_recv().ok()
    }

    pub fn cancel(&mut self) {
        self.task.abort();
        self.rx.close();
    }
}

impl Drop for ListRead {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl DownloadService {
    /// Starts reading the list at `url` from entry `first` (1 based), at most [`LIST_STEP`] entries. The browser's
    /// `cookies` are used only when the list can't be read without them. Must be called inside a Tokio runtime.
    pub fn read_list(&self, url: &str, first: u64, cookies: Option<String>) -> ListRead {
        let (tx, rx) = mpsc::channel(64);
        let inner = Arc::clone(&self.inner);
        let url = url.to_owned();
        let task = tokio::spawn(async move {
            let cookies = cookies.filter(|c| !c.trim().is_empty());
            let mut with_cookies = false;
            let mut updated = false;
            loop {
                let used = if with_cookies { cookies.as_deref() } else { None };
                match read_once(&inner, &url, first, used, &tx).await {
                    Attempt::Finished => return,
                    Attempt::Failed(e) => {
                        let retry_cookies = !with_cookies
                            && cookies.is_some()
                            && !matches!(
                                e,
                                ExtractError::Timeout
                                    | ExtractError::Stopped
                                    | ExtractError::Network(_)
                                    | ExtractError::Outdated(_)
                            );
                        if retry_cookies {
                            with_cookies = true;
                            continue;
                        }
                        if matches!(e, ExtractError::Outdated(_))
                            && !updated
                            && inner.may_update_ytdlp()
                            && matches!(inner.update_ytdlp().await, Ok(Some(_)))
                        {
                            updated = true;
                            continue;
                        }
                        let _ = tx.send(ListUpdate::Failed(e)).await;
                        return;
                    }
                }
            }
        });
        ListRead { rx, task }
    }
}

enum Attempt {
    Finished,
    /// Failed before giving anything, so it can be tried again.
    Failed(ExtractError),
}

async fn read_once(
    inner: &Inner,
    url: &str,
    first: u64,
    cookies: Option<&str>,
    tx: &mpsc::Sender<ListUpdate>,
) -> Attempt {
    let _slot = inner.page_slots.acquire().await;
    let extractor = match inner.extractor() {
        Ok(e) => e,
        Err(e) => return Attempt::Failed(e),
    };
    let (mut options, _tunnel) = inner.probe_options(url, true).await;
    let cookie_file = cookies.and_then(|c| write_cookie_file(&inner.platform.cache_dir(), url, c));
    options.cookies.clone_from(&cookie_file);
    let _cleanup = CookieFile(cookie_file);
    let last = first + LIST_STEP;
    let started = Instant::now();
    let mut stream = match extractor.stream_list(url, &options, first, last) {
        Ok(s) => s,
        Err(e) => return Attempt::Failed(e),
    };
    let mut gave = false;
    let mut batch = Vec::new();
    let mut flushed = Instant::now();
    let mut more = false;
    loop {
        match stream.next().await {
            Ok(Some(ListEvent::List { title, channel, count })) => {
                gave = true;
                if inner.platform.helper_kind() == HelperKind::Script {
                    inner.log.log(
                        LogLevel::Info,
                        LogCategory::Probe,
                        None,
                        &format!(
                            "yt-dlp's first list entry came after {:.1} s",
                            started.elapsed().as_secs_f64()
                        ),
                        None,
                    );
                }
                if tx.send(ListUpdate::List { title, channel, count }).await.is_err() {
                    return Attempt::Finished;
                }
            }
            Ok(Some(ListEvent::Entry(entry))) => {
                if entry.number.is_some_and(|n| n >= last) || stream.entries() > LIST_STEP {
                    more = true;
                    break;
                }
                batch.push(entry);
                if (batch.len() >= BATCH || flushed.elapsed() >= BATCH_EVERY)
                    && tx.send(ListUpdate::Entries(std::mem::take(&mut batch))).await.is_err()
                {
                    return Attempt::Finished;
                }
                if batch.is_empty() {
                    flushed = Instant::now();
                }
            }
            Ok(Some(ListEvent::Video(video))) => {
                let _ = tx.send(ListUpdate::Video(video)).await;
                return Attempt::Finished;
            }
            Ok(None) => break,
            Err(e) if !gave => return Attempt::Failed(e),
            Err(e) => {
                if !batch.is_empty() {
                    let _ = tx.send(ListUpdate::Entries(std::mem::take(&mut batch))).await;
                }
                let _ = tx.send(ListUpdate::Failed(e)).await;
                return Attempt::Finished;
            }
        }
    }
    if !batch.is_empty() && tx.send(ListUpdate::Entries(batch)).await.is_err() {
        return Attempt::Finished;
    }
    if more {
        drop(stream);
    } else if let Err(e) = stream.finish().await
        && !gave
    {
        return Attempt::Failed(e);
    }
    let _ = tx.send(ListUpdate::Done { more }).await;
    Attempt::Finished
}
