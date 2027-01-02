//! Notification pipeline on the Mac side: typed RPCs, dedup/priming tracker, OTP extraction,
//! sensitive-app redaction and the live feed that ties them to a [`TransportHandle`].
//!
//! [`TransportHandle`]: crate::TransportHandle

mod calls;
mod feed;
mod otp;
mod rpc;
mod sensitive;
mod tracker;

pub use calls::{caller, is_call};
pub use feed::{run_feed, FeedEvent, StaleReason, RESYNC_RETRY_INITIAL, RESYNC_RETRY_MAX};
pub use otp::extract_otp;
pub use sensitive::{is_sensitive_package, present, Presentation};
pub use tracker::{Decision, NotificationTracker, SnapshotOutcome, DEFAULT_CAPACITY};
