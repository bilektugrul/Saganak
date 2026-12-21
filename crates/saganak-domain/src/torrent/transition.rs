//! Every status change of a torrent download goes through [`transition`], so impossible states (sharing an
//! unfinished torrent, downloading with a reason to stop sharing) can't be reached.

use super::{SeedStop, StopCondition, WaitReason};
use crate::download::{ErrorKind, Status};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TState {
    pub status: Status,
    pub seed_stop: Option<SeedStop>,
    /// Every selected file is complete.
    pub finished: bool,
    /// The status to go back to after a recheck or a move.
    pub before: Option<Status>,
}

impl TState {
    pub const fn new(status: Status) -> Self {
        Self {
            status,
            seed_stop: None,
            finished: false,
            before: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TEvent {
    Start,
    Attempt,
    GotSlot {
        has_meta: bool,
    },
    MetadataArrived {
        stop_after: StopCondition,
    },
    CheckStarted,
    CheckDone {
        all_present: bool,
        stop_after: StopCondition,
    },
    NetworkClosed,
    NetworkOpened,
    Wait(WaitReason),
    AllSelectedDone,
    UserPause,
    UserResume,
    Fail(ErrorKind),
    SeedDecision(Option<SeedStop>),
    SeedStopped(SeedStop),
    SeedResumed,
    NewFilesSelected,
    NoFilesSelected,
    RecheckStarted,
    RecheckDone {
        ok: bool,
    },
    MoveStarted,
    MoveDone {
        ok: bool,
    },
    Scheduled,
    ScheduleFired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid {
    pub from: TState,
    pub event: TEvent,
}

const fn working(s: Status) -> bool {
    s.is_running() || s.is_pending()
}

/// # Errors
/// When `event` makes no sense in `state`; the caller logs it and keeps the state.
pub fn transition(state: TState, event: TEvent) -> Result<TState, Invalid> {
    use Status as S;
    use TEvent as E;
    let s = state.status;
    let to = |status: Status| TState {
        status,
        seed_stop: None,
        finished: state.finished && matches!(status, S::Completed | S::Seeding | S::Paused | S::Moving),
        before: None,
    };
    let next = match (s, event) {
        (S::Queued, E::Start) | (S::WaitingNetwork, E::Wait(_)) => Some(state),
        (S::Paused | S::Failed, E::Start | E::UserResume) | (S::Scheduled, E::ScheduleFired) => Some(to(S::Queued)),
        (S::Queued, E::Scheduled) => Some(to(S::Scheduled)),
        (S::Queued | S::Scheduled, E::Attempt) | (S::WaitingNetwork, E::NetworkOpened) => Some(to(S::Connecting)),
        (S::Connecting, E::GotSlot { has_meta: false }) => Some(to(S::Metadata)),
        (S::Metadata, E::MetadataArrived { stop_after }) => Some(to(if stop_after == StopCondition::Metadata {
            S::Paused
        } else {
            S::Checking
        })),
        (S::Connecting, E::GotSlot { has_meta: true }) | (S::Connecting | S::Downloading, E::CheckStarted) => {
            Some(to(S::Checking))
        }
        (
            S::Checking,
            E::CheckDone {
                all_present,
                stop_after,
            },
        ) if state.before.is_none() => Some(if all_present {
            TState {
                finished: true,
                ..to(S::Completed)
            }
        } else if stop_after == StopCondition::Checked {
            to(S::Paused)
        } else {
            to(S::Downloading)
        }),
        (S::Connecting | S::Downloading | S::Metadata | S::Checking, E::NetworkClosed | E::Wait(_)) => {
            Some(to(S::WaitingNetwork))
        }
        (S::Downloading | S::Checking, E::AllSelectedDone) => Some(TState {
            finished: true,
            ..to(S::Completed)
        }),
        (S::Paused | S::Completed, E::AllSelectedDone) if state.finished => Some(state),
        (S::Completed, E::SeedDecision(None) | E::SeedResumed) if state.finished => Some(TState {
            finished: true,
            ..to(S::Seeding)
        }),
        (S::Completed, E::SeedDecision(Some(stop))) | (S::Seeding, E::SeedStopped(stop)) => Some(TState {
            seed_stop: Some(stop),
            ..to(S::Completed)
        }),
        (S::Completed | S::Seeding, E::NewFilesSelected) => Some(TState {
            finished: false,
            ..to(S::Queued)
        }),
        (s, E::NoFilesSelected) if working(s) => Some(to(S::Paused)),
        (S::Seeding, E::UserPause) => Some(TState {
            seed_stop: Some(SeedStop::User),
            ..to(S::Completed)
        }),
        (s, E::UserPause) if working(s) => Some(to(S::Paused)),
        (s, E::Fail(_)) if working(s) || s == S::Seeding => Some(TState {
            finished: false,
            ..to(S::Failed)
        }),
        (S::Completed | S::Seeding | S::Paused, E::RecheckStarted) => Some(TState {
            finished: state.finished,
            before: Some(s),
            ..to(S::Checking)
        }),
        (S::Checking, E::RecheckDone { ok }) => state.before.map(|before| {
            if ok {
                TState {
                    finished: state.finished,
                    ..to(before)
                }
            } else {
                TState {
                    finished: false,
                    ..to(S::Paused)
                }
            }
        }),
        (S::Paused | S::Completed | S::Seeding, E::MoveStarted) => Some(TState {
            seed_stop: state.seed_stop,
            before: Some(s),
            ..to(S::Moving)
        }),
        (S::Moving, E::MoveDone { .. }) => state.before.map(|before| TState {
            seed_stop: state.seed_stop.filter(|_| before == S::Completed),
            ..to(before)
        }),
        _ => None,
    };
    next.ok_or(Invalid { from: state, event })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(status: Status) -> TState {
        TState::new(status)
    }

    fn done(status: Status) -> TState {
        TState {
            finished: true,
            ..st(status)
        }
    }

    #[test]
    fn every_row_of_the_table() {
        use Status as S;
        use TEvent as E;
        let ok: Vec<(TState, TEvent, Status)> = vec![
            (st(S::Queued), E::Attempt, S::Connecting),
            (st(S::Scheduled), E::Attempt, S::Connecting),
            (st(S::Connecting), E::GotSlot { has_meta: false }, S::Metadata),
            (st(S::Connecting), E::GotSlot { has_meta: true }, S::Checking),
            (
                st(S::Metadata),
                E::MetadataArrived {
                    stop_after: StopCondition::Nothing,
                },
                S::Checking,
            ),
            (
                st(S::Metadata),
                E::MetadataArrived {
                    stop_after: StopCondition::Metadata,
                },
                S::Paused,
            ),
            (
                st(S::Checking),
                E::CheckDone {
                    all_present: true,
                    stop_after: StopCondition::Checked,
                },
                S::Completed,
            ),
            (
                st(S::Checking),
                E::CheckDone {
                    all_present: false,
                    stop_after: StopCondition::Checked,
                },
                S::Paused,
            ),
            (
                st(S::Checking),
                E::CheckDone {
                    all_present: false,
                    stop_after: StopCondition::Nothing,
                },
                S::Downloading,
            ),
            (st(S::Downloading), E::NetworkClosed, S::WaitingNetwork),
            (st(S::Metadata), E::Wait(WaitReason::ProxyMissing), S::WaitingNetwork),
            (st(S::WaitingNetwork), E::NetworkOpened, S::Connecting),
            (st(S::Downloading), E::AllSelectedDone, S::Completed),
            (done(S::Completed), E::SeedDecision(None), S::Seeding),
            (
                done(S::Completed),
                E::SeedDecision(Some(SeedStop::Declined)),
                S::Completed,
            ),
            (done(S::Seeding), E::SeedStopped(SeedStop::Metered), S::Completed),
            (done(S::Completed), E::NewFilesSelected, S::Queued),
            (done(S::Seeding), E::NewFilesSelected, S::Queued),
            (st(S::Downloading), E::NoFilesSelected, S::Paused),
            (st(S::Downloading), E::UserPause, S::Paused),
            (done(S::Seeding), E::UserPause, S::Completed),
            (st(S::Paused), E::UserResume, S::Queued),
            (st(S::Failed), E::UserResume, S::Queued),
            (st(S::Downloading), E::Fail(ErrorKind::Torrent), S::Failed),
            (done(S::Seeding), E::Fail(ErrorKind::Storage), S::Failed),
            (done(S::Completed), E::RecheckStarted, S::Checking),
            (done(S::Paused), E::MoveStarted, S::Moving),
            (st(S::Queued), E::Scheduled, S::Scheduled),
            (st(S::Scheduled), E::ScheduleFired, S::Queued),
        ];
        for (from, event, want) in ok {
            let got = transition(from, event).unwrap_or_else(|e| panic!("{e:?}"));
            assert_eq!(got.status, want, "{from:?} + {event:?}");
        }
    }

    #[test]
    fn stops_rechecks_and_moves() {
        use Status as S;
        use TEvent as E;
        let stopped = transition(done(S::Seeding), E::UserPause).expect("valid");
        assert_eq!(stopped.seed_stop, Some(SeedStop::User));
        let resumed = transition(stopped, E::SeedResumed).expect("valid");
        assert_eq!((resumed.status, resumed.seed_stop), (S::Seeding, None));
        let rechecked = transition(
            transition(done(S::Seeding), E::RecheckStarted).expect("valid"),
            E::RecheckDone { ok: true },
        )
        .expect("valid");
        assert_eq!(rechecked.status, S::Seeding);
        let broken = transition(
            transition(done(S::Seeding), E::RecheckStarted).expect("valid"),
            E::RecheckDone { ok: false },
        )
        .expect("valid");
        assert_eq!((broken.status, broken.finished), (S::Paused, false));
        let moved = transition(
            transition(done(S::Completed), E::MoveStarted).expect("valid"),
            E::MoveDone { ok: true },
        )
        .expect("valid");
        assert_eq!(moved, done(S::Completed));
        let paused_done = done(S::Paused);
        assert_eq!(transition(paused_done, E::AllSelectedDone), Ok(paused_done));
        assert!(
            transition(st(S::Completed), E::SeedDecision(None)).is_err(),
            "unfinished"
        );
        assert!(transition(st(S::Paused), E::RecheckDone { ok: true }).is_err());
        assert!(transition(st(S::Completed), E::UserPause).is_err());
    }

    #[test]
    fn random_events_never_reach_impossible_states() {
        let events = [
            TEvent::Start,
            TEvent::Attempt,
            TEvent::GotSlot { has_meta: false },
            TEvent::GotSlot { has_meta: true },
            TEvent::MetadataArrived {
                stop_after: StopCondition::Nothing,
            },
            TEvent::MetadataArrived {
                stop_after: StopCondition::Metadata,
            },
            TEvent::CheckStarted,
            TEvent::CheckDone {
                all_present: true,
                stop_after: StopCondition::Nothing,
            },
            TEvent::CheckDone {
                all_present: false,
                stop_after: StopCondition::Checked,
            },
            TEvent::NetworkClosed,
            TEvent::NetworkOpened,
            TEvent::Wait(WaitReason::DiskGone),
            TEvent::AllSelectedDone,
            TEvent::UserPause,
            TEvent::UserResume,
            TEvent::Fail(ErrorKind::Network),
            TEvent::SeedDecision(None),
            TEvent::SeedDecision(Some(SeedStop::AwaitingConsent)),
            TEvent::SeedStopped(SeedStop::Background),
            TEvent::SeedResumed,
            TEvent::NewFilesSelected,
            TEvent::NoFilesSelected,
            TEvent::RecheckStarted,
            TEvent::RecheckDone { ok: true },
            TEvent::RecheckDone { ok: false },
            TEvent::MoveStarted,
            TEvent::MoveDone { ok: true },
            TEvent::Scheduled,
            TEvent::ScheduleFired,
        ];
        let mut seed: u32 = 12345;
        for _ in 0..200 {
            let mut state = TState::new(Status::Queued);
            for _ in 0..200 {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                if let Ok(next) = transition(state, events[seed as usize % events.len()]) {
                    state = next;
                }
                assert!(state.status != Status::Seeding || state.finished, "{state:?}");
                assert!(
                    state.status != Status::Downloading || state.seed_stop.is_none(),
                    "{state:?}"
                );
                assert!(
                    state.seed_stop.is_none() || matches!(state.status, Status::Completed | Status::Moving),
                    "{state:?}"
                );
            }
        }
    }
}
