//! Asking trackers: which ones may be asked, and what they answered.

pub mod heard;
mod plan;

pub use heard::Heard;
pub use plan::{DropReason, Reach, TrackerPlan, forward_url, host_allowed, plan, wanting_peers};
