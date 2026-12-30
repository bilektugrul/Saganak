//! What is sent to other devices, as the list shows it among the downloads.

use saganak_domain::download::{DEVICE_SCHEME, Download, DownloadId, ErrorKind, Failure, Status};
use saganak_domain::requests::{SentOffer, SentRequest, SentState};
use saganak_service::SendingStats;

// The states as `Labels.sending` numbers them.
const ASKING: i32 = 0;
const WAITS_FOR_DEVICE: i32 = 1;
const WAITS_FOR_ANSWER: i32 = 2;
const STARTING: i32 = 3;
const REJECTED: i32 = 4;
const EXPIRED: i32 = 5;
const FAILED: i32 = 6;
const RUNNING: i32 = 7;
const AWAY: i32 = 8;
const PAUSED_THERE: i32 = 9;
const HELD: i32 = 10;
const DONE: i32 = 11;
const STOPPED: i32 = 12;
const NOT_SAVED: i32 = 13;
const PAUSED: i32 = 14;

/// How the files of an offer go now.
#[derive(Clone, Copy, Debug, Default)]
pub struct Going {
    pub stats: Option<SendingStats>,
    /// The network's rule doesn't let them go.
    pub held: bool,
}

/// The number of something sent in the list, below those of all downloads.
pub const fn entry_id(sent: i64) -> DownloadId {
    DownloadId(-1 - sent)
}

/// Which of the things sent a number in the list stands for; `None` for a download.
pub const fn sent_id(id: DownloadId) -> Option<i64> {
    if id.0 < -1 { Some(-1 - id.0) } else { None }
}

/// The things sent and the downloads among `ids`.
pub fn split(ids: &[DownloadId]) -> (Vec<i64>, Vec<DownloadId>) {
    let sent = ids.iter().filter_map(|id| sent_id(*id)).collect();
    let downloads = ids.iter().copied().filter(|id| sent_id(*id).is_none()).collect();
    (sent, downloads)
}

/// Whether nothing among `ids` is a download.
pub fn all_sent(ids: &[DownloadId]) -> bool {
    !ids.is_empty() && ids.iter().all(|id| sent_id(*id).is_some())
}

/// Whether it was taken back here; no filter by state shows it.
pub fn is_stopped(d: &Download) -> bool {
    sent_id(d.id).is_some() && d.failure.is_some()
}

/// Files sent to a device.
#[derive(Clone, Debug)]
pub struct Sending {
    pub request: SentRequest,
    pub state: i32,
    /// Bytes per second.
    pub speed: u64,
    /// It in the form of a download, for the order, the filters and the row.
    pub entry: Download,
}

fn accepted(offer: &SentOffer, done: u64, going: Going) -> i32 {
    if offer.failed {
        NOT_SAVED
    } else if offer.on_hold {
        PAUSED
    } else if offer.paused {
        PAUSED_THERE
    } else if going.stats.is_some_and(|s| s.connected) {
        RUNNING
    } else if going.held {
        HELD
    } else if done == 0 {
        STARTING
    } else {
        AWAY
    }
}

const fn status(state: i32) -> Status {
    match state {
        ASKING | WAITS_FOR_DEVICE | WAITS_FOR_ANSWER | STARTING => Status::Queued,
        RUNNING => Status::Downloading,
        AWAY | HELD => Status::WaitingNetwork,
        PAUSED | PAUSED_THERE => Status::Paused,
        DONE => Status::Completed,
        _ => Status::Failed,
    }
}

impl Sending {
    pub fn new(request: SentRequest, going: Going) -> Self {
        let offer = request.offer.unwrap_or_default();
        let url = format!("{DEVICE_SCHEME}{}/{}", request.device_id, request.uid);
        let mut entry = Download::new(url, request.title.as_str(), request.created_at);
        entry.id = entry_id(request.id);
        entry.total_bytes = Some(offer.size);
        let mut sending = Self {
            request,
            state: ASKING,
            speed: 0,
            entry,
        };
        sending.go(going);
        sending
    }

    /// Takes over how its files go now; whether its state changed.
    pub fn go(&mut self, going: Going) -> bool {
        let offer = self.request.offer.unwrap_or_default();
        let done = going
            .stats
            .map_or(offer.done, |g| g.done.max(offer.done))
            .min(offer.size);
        let state = match self.request.state {
            SentState::Queued if self.request.tries == 0 => ASKING,
            SentState::Queued => WAITS_FOR_DEVICE,
            SentState::Delivered => WAITS_FOR_ANSWER,
            SentState::Accepted => accepted(&offer, done, going),
            SentState::Rejected => REJECTED,
            SentState::Expired => EXPIRED,
            SentState::Failed => FAILED,
            SentState::Done => DONE,
            SentState::Stopped => STOPPED,
        };
        self.speed = going.stats.filter(|_| state == RUNNING).map_or(0, |g| g.speed);
        self.entry.downloaded_bytes = done;
        self.entry.status = status(state);
        self.entry.failure = (state == STOPPED).then_some(Failure {
            kind: ErrorKind::OfferEnded,
            message: None,
        });
        std::mem::replace(&mut self.state, state) != state
    }

    /// The seconds until it is all sent.
    pub fn left(&self) -> Option<u64> {
        let size = self.entry.total_bytes.unwrap_or(0);
        size.saturating_sub(self.entry.downloaded_bytes).checked_div(self.speed)
    }

    pub const fn can_pause(&self) -> bool {
        matches!(self.state, STARTING | RUNNING | AWAY | HELD)
    }

    pub const fn is_paused(&self) -> bool {
        self.state == PAUSED
    }

    /// Whether files are left that didn't arrive and are no longer on their way.
    pub const fn can_repeat(&self) -> bool {
        matches!(self.state, REJECTED | EXPIRED | FAILED | STOPPED | NOT_SAVED)
    }

    /// Whether resuming sends it again. One that was turned down or taken back needs to be asked for by name.
    pub const fn retries(&self) -> bool {
        matches!(self.state, FAILED | NOT_SAVED)
    }

    pub const fn is_over(&self) -> bool {
        matches!(self.state, REJECTED | EXPIRED | FAILED | DONE | STOPPED)
    }
}
