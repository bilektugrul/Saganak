use std::time::Duration;

/// How long a connection may stay quiet before it's let go and its part is asked for again.
#[derive(Clone, Copy, Debug)]
pub struct Patience {
    /// While others receive data.
    pub among_others: Duration,
    /// When nothing arrives anywhere; then one connection at a time tries again.
    pub alone: Duration,
}

/// How often a waiting connection looks around.
pub const LOOK_EVERY: Duration = Duration::from_millis(500);

impl Default for Patience {
    fn default() -> Self {
        Self {
            among_others: Duration::from_secs(4),
            alone: Duration::from_secs(10),
        }
    }
}

impl Patience {
    /// `quiet` is how long nothing came, and `others` how long after that other connections still got data. `alone`
    /// allows trying although nobody gets any. Each of the `tries` in a row that brought nothing doubles the wait.
    pub fn is_over(&self, quiet: Duration, others: Duration, alone: bool, tries: u32) -> bool {
        let times = 1 << tries.min(3);
        (quiet >= self.among_others * times && others >= self.among_others / 2 * times)
            || (alone && quiet >= self.alone * times)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_connection_is_let_go_sooner_while_others_receive() {
        let patience = Patience::default();
        for (quiet, others, alone, tries, over) in [
            (3, 3, false, 0, false),
            (4, 1, false, 0, false),
            (4, 2, false, 0, true),
            (4, 4, false, 1, false),
            (8, 4, false, 1, true),
            (31, 31, false, 9, false),
            (32, 32, false, 9, true),
            (29, 0, false, 0, false),
            (9, 0, true, 0, false),
            (10, 0, true, 0, true),
            (10, 0, true, 1, false),
        ] {
            let secs = Duration::from_secs;
            assert_eq!(
                patience.is_over(secs(quiet), secs(others), alone, tries),
                over,
                "{quiet} s quiet, others {others} s, alone {alone}, {tries} tries"
            );
        }
    }
}
