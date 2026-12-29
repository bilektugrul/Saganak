//! What a torrent moved and wasted since the app was opened, and since the torrent was last started.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionTotals {
    pub down: u64,
    pub up: u64,
    pub wasted: u64,
}

impl SessionTotals {
    const fn since(self, mark: Self) -> Self {
        Self {
            down: self.down.saturating_sub(mark.down),
            up: self.up.saturating_sub(mark.up),
            wasted: self.wasted.saturating_sub(mark.wasted),
        }
    }
}

#[derive(Default)]
pub(super) struct Session {
    totals: SessionTotals,
    /// The totals when the torrent last started.
    mark: SessionTotals,
    /// It was paused or waited for its turn, so its next start counts as a new one.
    rested: bool,
    /// Wasted before the engine's counters last began anew.
    before: u64,
    fetched: u64,
    unchecked: u64,
    last: u64,
}

impl Session {
    pub(super) const fn moved(&mut self, down: u64, up: u64) {
        self.totals.down += down;
        self.totals.up += up;
    }

    /// `fetched` and `checked` count from when the engine last started the torrent; `unfinished` is what the pieces
    /// still coming hold. What was fetched counts as wasted once it is in neither, on two looks in a row since it may
    /// still be on its way to the disk.
    pub(super) fn look(&mut self, fetched: u64, checked: u64, unfinished: u64) {
        if fetched < self.fetched {
            self.before += self.unchecked;
            self.last = 0;
        }
        self.fetched = fetched;
        self.unchecked = fetched.saturating_sub(checked);
        let now = self.unchecked.saturating_sub(unfinished);
        self.totals.wasted = self.before + now.min(self.last);
        self.last = now;
    }

    pub(super) const fn rest(&mut self) {
        self.rested = true;
    }

    pub(super) const fn start(&mut self) {
        if !self.rested {
            return;
        }
        self.rested = false;
        // Pieces that weren't finished are fetched again, so they belong to the time before.
        self.mark = SessionTotals {
            wasted: self.before + self.unchecked,
            ..self.totals
        };
    }

    pub(super) const fn since_opened(&self) -> SessionTotals {
        self.totals
    }

    pub(super) const fn since_started(&self) -> SessionTotals {
        self.totals.since(self.mark)
    }
}
