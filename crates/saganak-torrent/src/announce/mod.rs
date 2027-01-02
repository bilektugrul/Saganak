//! Asking trackers: which ones may be asked, over which way, and what they answered.

mod announcer;
pub mod heard;
pub(crate) mod http;
mod peers;
mod plan;
pub mod swarm;
pub mod udp;

pub use announcer::{Announcer, Way};
pub use heard::Heard;
pub use plan::{DropReason, Reach, TrackerPlan, forward_url, host_allowed, plan, wanting_peers};

/// What a torrent just did, as its trackers are told it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Event {
    #[default]
    None,
    Started,
    Completed,
    Stopped,
}
