//! What a torrent downloaded, kept while it rests: librqbit counts from zero again after every pause.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fetched {
    /// Everything peers sent.
    pub all: u64,
    /// The part in complete and checked pieces.
    pub checked: u64,
}

impl std::ops::Add for Fetched {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            all: self.all + other.all,
            checked: self.checked + other.checked,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Counted {
    before: Fetched,
    running: Fetched,
}

impl Counted {
    /// Takes librqbit's figures, `None` while the torrent isn't running, and gives the sum over its pauses.
    pub fn look(&mut self, running: Option<Fetched>) -> Fetched {
        let running = running.unwrap_or_default();
        if running.all < self.running.all || running.checked < self.running.checked {
            self.before = self.before + self.running;
        }
        self.running = running;
        self.before + running
    }

    /// The torrent was paused with these figures.
    pub fn paused(&mut self, last: Option<Fetched>) {
        if last.is_some() {
            self.look(last);
        }
        self.look(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn fetched(all: u64, checked: u64) -> Fetched {
        Fetched { all, checked }
    }

    #[test]
    fn figures_add_up_over_pauses() {
        let mut c = Counted::default();
        assert_eq!(c.look(Some(fetched(30, 20))), fetched(30, 20));
        c.paused(Some(fetched(50, 40)));
        assert_eq!(c.look(None), fetched(50, 40));
        assert_eq!(c.look(None), fetched(50, 40), "nothing counts twice");
        assert_eq!(
            c.look(Some(fetched(70, 60))),
            fetched(120, 100),
            "more than before the pause at the first look"
        );
        c.paused(None);
        assert_eq!(c.look(Some(fetched(5, 0))), fetched(125, 100));
    }

    #[test]
    fn a_restart_nobody_saw_is_noticed() {
        let mut c = Counted::default();
        c.look(Some(fetched(50, 40)));
        assert_eq!(c.look(Some(fetched(10, 0))), fetched(60, 40));
        assert_eq!(c.look(Some(fetched(20, 10))), fetched(70, 50));
    }
}
