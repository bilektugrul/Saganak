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
    /// Came already, but in pieces that aren't complete.
    arriving: u64,
}

impl Session {
    pub(super) const fn moved(&mut self, down: u64, up: u64) {
        self.totals.down += down;
        self.totals.up += up;
    }

    pub(super) const fn arriving(&mut self, bytes: u64) {
        self.arriving = bytes;
    }

    /// `fetched` and `checked` count from when the torrent was added to the engine; `unfinished` is what the pieces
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

    /// Nothing is on its way to the disk while it is paused, so one look is enough.
    pub(super) const fn paused(&mut self) {
        self.totals.wasted = self.before + self.last;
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
        SessionTotals {
            down: self.totals.down + self.arriving,
            ..self.totals
        }
    }

    pub(super) const fn since_started(&self) -> SessionTotals {
        self.since_opened().since(self.mark)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wasted(looks: &[(u64, u64, u64)]) -> u64 {
        let mut s = Session::default();
        for &(fetched, checked, unfinished) in looks {
            s.look(fetched, checked, unfinished);
        }
        s.since_opened().wasted
    }

    #[test]
    fn data_on_its_way_is_not_wasted() {
        assert_eq!(wasted(&[(100, 0, 100), (100, 0, 100)]), 0, "in an unfinished piece");
        assert_eq!(wasted(&[(116, 0, 100), (116, 0, 116)]), 0, "written a moment later");
    }

    #[test]
    fn what_came_twice_is_wasted() {
        assert_eq!(wasted(&[(150, 100, 0)]), 0, "it may still be written");
        assert_eq!(wasted(&[(150, 100, 0), (150, 100, 0)]), 50);
    }

    #[test]
    fn one_look_is_enough_while_paused() {
        let mut s = Session::default();
        s.look(150, 100, 0);
        s.paused();
        assert_eq!(s.since_opened().wasted, 50);
        s.look(150, 100, 0);
        s.paused();
        assert_eq!(s.since_opened().wasted, 50);
    }

    #[test]
    fn a_pause_wastes_what_was_not_checked() {
        let paused = [(150, 100, 50), (0, 0, 0), (0, 0, 0)];
        assert_eq!(wasted(&paused), 50);
        let again = [paused.as_slice(), &[(30, 0, 30), (30, 0, 30)]].concat();
        assert_eq!(wasted(&again), 50);
    }

    #[test]
    fn unfinished_pieces_count_as_downloaded_while_they_come() {
        let mut s = Session::default();
        s.moved(100, 0);
        s.arriving(30);
        assert_eq!((s.since_opened().down, s.since_started().down), (130, 130));
        s.arriving(0);
        s.rest();
        s.start();
        s.arriving(20);
        assert_eq!((s.since_opened().down, s.since_started().down), (120, 20));
    }

    #[test]
    fn only_a_start_after_a_rest_counts_anew() {
        let mut s = Session::default();
        s.moved(100, 10);
        s.look(150, 100, 50);
        s.start();
        assert_eq!(s.since_started(), s.since_opened(), "it never rested");
        s.rest();
        s.start();
        s.look(0, 0, 0);
        s.moved(5, 1);
        s.start();
        let totals = |down, up, wasted| SessionTotals { down, up, wasted };
        assert_eq!(s.since_started(), totals(5, 1, 0));
        assert_eq!(s.since_opened(), totals(105, 11, 50));
    }
}
