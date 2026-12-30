//! How much of the offered files went out, counted while connections carry them.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use saganak_domain::requests::{FileState, SentFile};
use saganak_engine::{SpeedMeter, now_ms};
use tokio::sync::watch;

use super::WeakService;
use crate::service::{DownloadService, lock};

/// How long an offer without a connection still counts as being sent; its receiver may only be between two files.
const QUIET: Duration = Duration::from_secs(15);

/// An offer whose files are being fetched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SendingStats {
    pub done: u64,
    pub total: u64,
    /// Bytes per second.
    pub speed: u64,
    /// Whether a connection carries one of its files now.
    pub connected: bool,
}

struct FileFlow {
    size: u64,
    /// What the receiver had when its first connection opened.
    had: u64,
    sent: Arc<AtomicU64>,
    open: usize,
}

impl FileFlow {
    fn done(&self) -> u64 {
        self.had
            .saturating_add(self.sent.load(Ordering::Relaxed))
            .min(self.size)
    }
}

struct OfferFlow {
    /// Its row among what was sent.
    id: i64,
    files: HashMap<u32, FileFlow>,
    /// All bytes that went out, for the speed.
    sent: Arc<AtomicU64>,
    meter: SpeedMeter,
    quiet_since: Instant,
}

impl OfferFlow {
    fn connected(&self) -> bool {
        self.files.values().any(|f| f.open > 0)
    }
}

#[derive(Default)]
pub(super) struct Flows {
    offers: HashMap<String, OfferFlow>,
    /// Whether they are looked at every second.
    ticking: bool,
}

impl Flows {
    pub fn is_empty(&self) -> bool {
        self.offers.is_empty()
    }
}

/// One connection that carries a file.
pub(super) struct Carrying {
    service: WeakService,
    uid: String,
    no: u32,
    file: Arc<AtomicU64>,
    offer: Arc<AtomicU64>,
}

impl Carrying {
    /// Counts what goes out over it.
    pub fn counter(&self) -> Box<dyn Fn(u64) + Send + Sync> {
        let (file, offer) = (Arc::clone(&self.file), Arc::clone(&self.offer));
        Box::new(move |bytes| {
            file.fetch_add(bytes, Ordering::Relaxed);
            offer.fetch_add(bytes, Ordering::Relaxed);
        })
    }
}

impl Drop for Carrying {
    fn drop(&mut self) {
        let Some(service) = self.service.upgrade() else { return };
        let mut flows = lock(&service.inner.devices.flows);
        if let Some(offer) = flows.offers.get_mut(&self.uid) {
            if let Some(file) = offer.files.get_mut(&self.no) {
                file.open = file.open.saturating_sub(1);
            }
            offer.quiet_since = Instant::now();
        }
    }
}

impl DownloadService {
    /// The offers being fetched now, by the ids of [`Self::sent`].
    pub fn sending(&self) -> watch::Receiver<BTreeMap<i64, SendingStats>> {
        self.inner.devices.flowing.subscribe()
    }

    /// Notes a new connection for a file. `had` is what the receiver says it has of it.
    pub(super) fn carry(&self, id: i64, uid: &str, file: &SentFile, had: u64) -> Carrying {
        let mut flows = lock(&self.inner.devices.flows);
        let offer = flows.offers.entry(uid.to_owned()).or_insert_with(|| OfferFlow {
            id,
            files: HashMap::new(),
            sent: Arc::default(),
            meter: SpeedMeter::default(),
            quiet_since: Instant::now(),
        });
        let flow = offer.files.entry(file.no).or_insert_with(|| FileFlow {
            size: file.size,
            had: 0,
            sent: Arc::default(),
            open: 0,
        });
        if flow.open == 0 {
            flow.had = had.min(file.size);
            flow.sent = Arc::default();
        }
        flow.open += 1;
        let carrying = Carrying {
            service: self.downgrade(),
            uid: uid.to_owned(),
            no: file.no,
            file: Arc::clone(&flow.sent),
            offer: Arc::clone(&offer.sent),
        };
        if !std::mem::replace(&mut flows.ticking, true) {
            let service = self.downgrade();
            tokio::spawn(async move {
                while service.upgrade().is_some_and(|s| s.tick()) {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            });
        }
        carrying
    }

    /// Notes in the files of an offer what went out of them since they were last saved.
    pub(super) fn add_flow(&self, uid: &str, files: &mut [SentFile]) {
        let flows = lock(&self.inner.devices.flows);
        let Some(offer) = flows.offers.get(uid) else { return };
        for file in files.iter_mut().filter(|f| f.state != FileState::Done) {
            if let Some(flow) = offer.files.get(&file.no) {
                file.done = flow.done();
            }
        }
    }

    /// Publishes how far the offers are; false when none is being fetched any more.
    fn tick(&self) -> bool {
        let uids: Vec<String> = lock(&self.inner.devices.flows).offers.keys().cloned().collect();
        let kept: HashMap<String, Vec<SentFile>> = uids
            .into_iter()
            .map(|uid| {
                let files = self.files_of(&uid);
                (uid, files)
            })
            .collect();
        let now = u64::try_from(now_ms()).unwrap_or(0);
        let mut stats = BTreeMap::new();
        let mut over = Vec::new();
        let goes_on = {
            let mut flows = lock(&self.inner.devices.flows);
            for (uid, files) in &kept {
                let Some(offer) = flows.offers.get_mut(uid) else {
                    continue;
                };
                let settled = files.iter().all(|f| f.state.is_final());
                if !offer.connected() && (settled || offer.quiet_since.elapsed() >= QUIET) {
                    over.extend(flows.offers.remove(uid).map(|offer| (uid.clone(), offer)));
                    continue;
                }
                let done = files.iter().map(|f| match (f.state, offer.files.get(&f.no)) {
                    (FileState::Done, _) => f.size,
                    (_, Some(flow)) => flow.done(),
                    (_, None) => f.done,
                });
                let sent = SendingStats {
                    done: done.sum(),
                    total: files.iter().map(|f| f.size).sum(),
                    speed: offer.meter.sample(offer.sent.load(Ordering::Relaxed), now),
                    connected: offer.connected(),
                };
                stats.insert(offer.id, sent);
            }
            flows.ticking = !flows.offers.is_empty();
            flows.ticking
        };
        for (uid, offer) in &over {
            self.save_flow(uid, offer);
        }
        self.inner.devices.flowing.send_if_modified(|now| {
            let changed = *now != stats;
            *now = stats;
            changed
        });
        if !over.is_empty() {
            self.devices_changed();
            self.inner.check_done();
        }
        goes_on
    }

    fn save_flow(&self, uid: &str, offer: &OfferFlow) {
        for (no, flow) in &offer.files {
            if let Err(e) = self.inner.db.sent().set_done(uid, *no, flow.done()) {
                self.sent_failed(&e);
            }
        }
    }

    /// Keeps how far the offers are when the app closes.
    pub(crate) fn save_flows(&self) {
        let offers = std::mem::take(&mut lock(&self.inner.devices.flows).offers);
        for (uid, offer) in &offers {
            self.save_flow(uid, offer);
        }
    }
}
