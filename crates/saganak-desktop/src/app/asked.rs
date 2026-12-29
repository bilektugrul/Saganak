//! What the open dialog is about. The selection may change under it, and an answer may come once it is closed.

use saganak_domain::download::DownloadId;

use super::Presenter;

#[derive(Default)]
pub struct Asked {
    pub ids: Vec<DownloadId>,
    /// The tracker or peer the dialog is about.
    #[cfg(feature = "torrent")]
    pub target: String,
    turn: u64,
}

impl Asked {
    pub fn open(&mut self, ids: Vec<DownloadId>) {
        self.ids = ids;
        #[cfg(feature = "torrent")]
        self.target.clear();
        self.turn += 1;
    }

    pub const fn turn(&self) -> u64 {
        self.turn
    }

    /// Whether no other dialog was opened since this turn.
    pub const fn is(&self, turn: u64) -> bool {
        self.turn == turn
    }
}

impl Presenter {
    pub(super) fn ask_about(&self, ids: Vec<DownloadId>) {
        self.state.borrow_mut().asked.open(ids);
    }

    /// The first download the open dialog is about, and its turn.
    pub(super) fn asked(&self) -> Option<(DownloadId, u64)> {
        let s = self.state.borrow();
        s.asked.ids.first().map(|id| (*id, s.asked.turn()))
    }

    pub(super) fn still_asked(&self, turn: u64) -> bool {
        self.state.borrow().asked.is(turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_for_an_earlier_dialog_is_told_apart() {
        let mut asked = Asked::default();
        asked.open(vec![DownloadId(1)]);
        let first = asked.turn();
        assert!(asked.is(first));
        asked.open(vec![DownloadId(1)]);
        assert!(!asked.is(first), "the same download, asked about anew");
        assert_eq!(asked.ids, [DownloadId(1)]);
    }
}
