//! Recording a live HLS playlist: it is read again and again, and each new segment is appended to the file in order.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use saganak_domain::request::RequestOptions;
use saganak_engine::{Sink, Throttle};
use saganak_net::{DownloadError, HttpClient, RangeRequest, Slice, headers};
use tokio::sync::watch;

use crate::hls::{self, Playlist};
use crate::model::{Key, Media, Segment};
use crate::{crypto, fetch_text};

/// Segments taken from the playlist when recording starts, so it begins close to what players show as live.
const START_SEGMENTS: usize = 3;
/// A playlist that hasn't grown for this many rounds has ended.
const QUIET_ROUNDS: u32 = 12;

/// What has been recorded so far; read by the live view.
#[derive(Debug, Default)]
pub struct LiveProgress {
    pub bytes: AtomicU64,
    /// Recorded media time.
    pub millis: AtomicU64,
    pub segments: AtomicU64,
}

/// Why a recording ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveEnd {
    /// It was told to stop.
    Stopped,
    /// The broadcast ended (the playlist closed or stopped growing).
    Ended,
    /// The time limit was reached.
    Limit,
}

/// Records one media playlist into a sink.
pub struct LiveRecorder {
    pub client: HttpClient,
    pub url: String,
    pub request: RequestOptions,
    pub sink: Arc<dyn Sink>,
    pub progress: Arc<LiveProgress>,
    pub throttles: Vec<Arc<Throttle>>,
    /// Stops after this much media time.
    pub limit: Option<Duration>,
    /// Nothing is asked for while this is `false`; what is broadcast meanwhile isn't recorded.
    pub network: Option<watch::Receiver<bool>>,
}

impl LiveRecorder {
    /// Records until `stop` turns true, the broadcast ends or the limit is reached.
    pub async fn record(&self, mut stop: watch::Receiver<bool>) -> Result<LiveEnd, DownloadError> {
        let mut last: Option<u64> = None;
        let mut keys: HashMap<String, [u8; 16]> = HashMap::new();
        let mut quiet = 0;
        let mut init_done = false;
        'playlist: loop {
            self.allowed(&mut stop).await;
            if *stop.borrow() {
                return Ok(LiveEnd::Stopped);
            }
            let media = self.playlist().await?;
            if !init_done {
                if let Some(init) = &media.init {
                    let range = init.range.map(|(a, b)| RangeRequest::closed(a, b));
                    let data = self.fetch(&init.url, range.as_ref()).await?;
                    self.write(&data)?;
                }
                init_done = true;
            }
            let fresh: Vec<&Segment> = match last {
                Some(seen) => media.segments.iter().filter(|s| s.sequence > seen).collect(),
                None => media.segments.iter().rev().take(START_SEGMENTS).rev().collect(),
            };
            quiet = if fresh.is_empty() { quiet + 1 } else { 0 };
            for segment in fresh {
                if *stop.borrow() {
                    return Ok(LiveEnd::Stopped);
                }
                // The rest may be gone from the server once the network is allowed again.
                if self.held() {
                    continue 'playlist;
                }
                self.save_segment(&media, segment, &mut keys).await?;
                last = Some(segment.sequence);
                if self.limit.is_some_and(|l| self.recorded() >= l) {
                    return Ok(LiveEnd::Limit);
                }
            }
            if media.end_list || quiet >= QUIET_ROUNDS {
                return Ok(LiveEnd::Ended);
            }
            let wait = Self::poll_wait(&media);
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                _ = stop.changed() => {}
            }
        }
    }

    fn held(&self) -> bool {
        self.network.as_ref().is_some_and(|on| !*on.borrow())
    }

    async fn allowed(&self, stop: &mut watch::Receiver<bool>) {
        let Some(mut network) = self.network.clone() else {
            return;
        };
        let opened = async {
            let _ = network.wait_for(|on| *on).await;
        };
        let stopped = async {
            let _ = stop.wait_for(|on| *on).await;
        };
        tokio::select! {
            () = opened => {}
            () = stopped => {}
        }
    }

    fn recorded(&self) -> Duration {
        Duration::from_millis(self.progress.millis.load(Ordering::Relaxed))
    }

    /// Half a segment's length: new segments are caught soon after they appear.
    fn poll_wait(media: &Media) -> Duration {
        let longest = media.segments.iter().map(|s| s.duration).fold(0.0_f64, f64::max);
        Duration::from_secs_f64((longest / 2.0).clamp(1.0, 10.0))
    }

    async fn playlist(&self) -> Result<Media, DownloadError> {
        let text = fetch_text(&self.client, &self.url, &self.request, hls::is_playlist)
            .await?
            .ok_or_else(|| DownloadError::Unknown("The live playlist could not be read".into()))?;
        match hls::parse(&text, &self.url) {
            Playlist::Media(media) => Ok(media),
            Playlist::Master(_) => Err(DownloadError::Unknown("A live quality list has no segments".into())),
        }
    }

    async fn save_segment(
        &self,
        media: &Media,
        segment: &Segment,
        keys: &mut HashMap<String, [u8; 16]>,
    ) -> Result<(), DownloadError> {
        let range = segment.range.map(|(a, b)| RangeRequest::closed(a, b));
        let raw = self.fetch(&segment.url, range.as_ref()).await?;
        let plain = match &segment.key {
            Some(key) => self.decrypt(raw, key, segment.sequence, media.is_ts(), keys).await?,
            None => raw,
        };
        let data = if media.is_ts() {
            crypto::strip_disguise(plain)
        } else {
            plain
        };
        self.write(&data)?;
        self.progress.segments.fetch_add(1, Ordering::Relaxed);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        self.progress
            .millis
            .fetch_add((segment.duration * 1000.0) as u64, Ordering::Relaxed);
        Ok(())
    }

    async fn decrypt(
        &self,
        data: Vec<u8>,
        key: &Key,
        sequence: u64,
        ts: bool,
        keys: &mut HashMap<String, [u8; 16]>,
    ) -> Result<Vec<u8>, DownloadError> {
        if key.method != "AES-128" {
            return Err(DownloadError::Unknown(format!(
                "{} encrypted (DRM) streams can't be downloaded",
                key.method
            )));
        }
        let uri = key
            .uri
            .as_ref()
            .ok_or_else(|| DownloadError::Unknown("The encryption key has no address".into()))?;
        let secret = if let Some(k) = keys.get(uri) {
            *k
        } else {
            let bytes = self.fetch(uri, None).await?;
            let k: [u8; 16] = bytes
                .as_slice()
                .try_into()
                .map_err(|_| DownloadError::Unknown(format!("Invalid encryption key ({} bytes)", bytes.len())))?;
            keys.insert(uri.clone(), k);
            k
        };
        let iv = key.iv.unwrap_or_else(|| crypto::sequence_iv(sequence));
        crypto::decrypt(&data, &secret, &iv, ts)
            .ok_or_else(|| DownloadError::Unknown(format!("Could not decrypt segment ({} bytes)", data.len())))
    }

    async fn fetch(&self, url: &str, range: Option<&RangeRequest>) -> Result<Vec<u8>, DownloadError> {
        let mut attempt = 0u32;
        loop {
            match self.fetch_once(url, range).await {
                Ok(body) => return Ok(body),
                Err(e)
                    if attempt < 4
                        && !matches!(
                            e,
                            DownloadError::Http {
                                code: 401 | 403 | 404 | 410,
                                ..
                            }
                        ) =>
                {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(500 * u64::from(attempt))).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn fetch_once(&self, url: &str, range: Option<&RangeRequest>) -> Result<Vec<u8>, DownloadError> {
        let started = Instant::now();
        let mut response = self.client.send(self.client.get(url, &self.request, range)).await?;
        if !response.status().is_success() {
            return Err(headers::error_from_response(response).await);
        }
        let mut slice = Slice::of(&response, range)?;
        let mut body = Vec::new();
        while !slice.is_full()
            && let Some(chunk) = response.chunk().await?
        {
            for throttle in &self.throttles {
                throttle.acquire(chunk.len()).await;
            }
            body.extend_from_slice(slice.take(&chunk));
            if started.elapsed() > Duration::from_mins(5) {
                return Err(DownloadError::Unknown("A live segment took too long".into()));
            }
        }
        slice.end()?;
        Ok(body)
    }

    fn write(&self, data: &[u8]) -> Result<(), DownloadError> {
        let at = self.progress.bytes.load(Ordering::SeqCst);
        self.sink
            .write_at(at, data)
            .map_err(|e| DownloadError::Storage(e.to_string()))?;
        self.progress.bytes.fetch_add(data.len() as u64, Ordering::SeqCst);
        Ok(())
    }
}
