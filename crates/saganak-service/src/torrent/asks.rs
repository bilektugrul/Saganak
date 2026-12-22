//! The question whether finished torrents are shared: asked once for all that wait, and the remembered answer.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use saganak_domain::download::{DownloadId, Status};
use saganak_domain::torrent::{SeedStop, ShareAfter, ShareChoice};

use super::machine;
use crate::events::ServiceEvent;
use crate::service::{DownloadService, Inner};

/// Torrents that finish within this time are asked about together.
const GATHER: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareAnswer {
    /// Within the limits from the settings.
    Limits,
    Always,
    Never,
}

impl ShareAnswer {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Limits => "LIMITS",
            Self::Always => "ALWAYS",
            Self::Never => "NEVER",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Limits, Self::Always, Self::Never]
            .into_iter()
            .find(|a| a.as_str() == text)
    }
}

impl Inner {
    /// The answer that counts for torrents finishing now, when the user asked to be remembered.
    pub(super) fn remembered_share(&self) -> Option<ShareAnswer> {
        let kept = self.db.values().get(machine::SHARE_CONSENT).ok().flatten()?;
        (self.settings().torrent_share_after == ShareAfter::Ask)
            .then(|| ShareAnswer::parse(&kept))
            .flatten()
    }

    pub(super) fn share_without_end(&self, id: DownloadId) {
        self.repo.update(id, |d| {
            if let Some(t) = d.torrent.as_mut().filter(|t| t.share == ShareChoice::Global) {
                t.share = ShareChoice::Unlimited;
            }
        });
    }

    fn share_asks(&self) -> Vec<DownloadId> {
        self.repo.ids_where(|d| {
            d.status == Status::Completed
                && d.torrent
                    .as_ref()
                    .is_some_and(|t| t.seed_stop == Some(SeedStop::AwaitingConsent))
        })
    }

    /// Announces every torrent waiting for an answer, once a little time passed without another call.
    pub(super) fn ask_to_share(self: &Arc<Self>) {
        if self.torrent.asking.swap(true, Ordering::AcqRel) {
            return;
        }
        let inner = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(GATHER).await;
            let Some(inner) = inner.upgrade() else { return };
            inner.torrent.asking.store(false, Ordering::Release);
            let ids = inner.share_asks();
            if !ids.is_empty() {
                let _ = inner.events.send(ServiceEvent::ShareAsk(ids));
            }
        });
    }
}

impl DownloadService {
    /// Finished torrents waiting for the user to say whether they are shared.
    pub fn share_asks(&self) -> Vec<DownloadId> {
        self.inner.share_asks()
    }

    /// Carries out the user's answer for the torrents still waiting for one; `remember` uses it for later ones too.
    pub fn answer_share(&self, ids: &[DownloadId], answer: ShareAnswer, remember: bool) {
        let inner = &self.inner;
        if remember {
            let _ = inner.db.values().set(machine::SHARE_CONSENT, answer.as_str());
        }
        for id in inner.share_asks().into_iter().filter(|id| ids.contains(id)) {
            match answer {
                ShareAnswer::Never => inner.note_seed_stop(id, Some(SeedStop::Declined)),
                ShareAnswer::Always => {
                    inner.share_without_end(id);
                    inner.share_agreed(id);
                }
                ShareAnswer::Limits => inner.share_agreed(id),
            }
        }
    }
}
