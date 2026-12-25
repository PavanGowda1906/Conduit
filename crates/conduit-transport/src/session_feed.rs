//! One runner for every per-session push feed (R-10).
//!
//! Each feed used to hand-write the same loop over the state channel and `subscribe_push()`
//! with its own idea of "a new session started". The runner owns that decision:
//!
//! * **up:** the tunnel is `Active` with a session number ([`TransportHandle::session_epoch`])
//!   the feed has not seen yet. That covers the first session, every reconnect and an Auto-mode
//!   Wi-Fi -> USB move that never leaves `Active`. State and epoch come from one
//!   [`SessionSnapshot`](crate::SessionSnapshot) (R-02), so they always belong together.
//! * **down:** the session that was up is gone, either because the tunnel left `Active`
//!   ([`SessionDown::Left`]) or because a new session replaced it ([`SessionDown::Replaced`],
//!   always followed by `up`).
//!
//! What a lagged push receiver means stays the feed's decision: [`SessionFeed::lagged`] has no
//! default. RPCs a feed awaits from these hooks carry the transport's call deadline (R-11), so a
//! stuck phone can no longer park a feed forever.

use crate::manager::TransportHandle;
use conduit_protocol::Push;
use std::future::Future;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

/// Why the session a feed saw come up is no longer current.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionDown {
    /// The tunnel left `Active` (disconnect, failure, reconnecting).
    Left,
    /// A new session replaced it without leaving `Active` (Auto-mode Wi-Fi -> USB). The phone
    /// dropped whatever it kept for the old one. `up` follows at once.
    Replaced,
}

/// A feed driven by [`run_session_feed`].
pub trait SessionFeed: Send {
    /// A new authenticated session is live: re-arm whatever the phone keeps per session.
    fn up(&mut self, handle: &TransportHandle) -> impl Future<Output = ()> + Send;
    /// The session that was up ended.
    fn down(&mut self, handle: &TransportHandle, why: SessionDown);
    /// One push from the phone (any topic; ignore what is not yours).
    fn push(&mut self, handle: &TransportHandle, push: &Push) -> impl Future<Output = ()> + Send;
    /// Pushes were lost (the receiver lagged). No default: each feed decides.
    fn lagged(&mut self, handle: &TransportHandle) -> impl Future<Output = ()> + Send;
    /// The transport is gone; the runner returns right after.
    fn closed(&mut self) {}
    /// Something slow the feed does beside the pushes (a fetch), so that they never wait for it.
    /// Dropped and called again whenever something else happens first: keep the state in `self`.
    fn work(&mut self) -> impl Future<Output = ()> + Send {
        std::future::pending()
    }
    /// An optional wake-up time (a retry); `on_deadline` runs when it passes.
    fn deadline(&self) -> Option<Instant> {
        None
    }
    fn on_deadline(&mut self, _handle: &TransportHandle) -> impl Future<Output = ()> + Send {
        async {}
    }
}

/// Tracks which session a feed has seen come up and turns state wakes into `up` / `down`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SessionEdge {
    current: Option<u64>,
}

/// What a state wake means for a feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    None,
    Up,
    Down,
    ReplacedThenUp,
}

impl SessionEdge {
    pub(crate) fn observe(&mut self, active: bool, epoch: u64) -> Edge {
        match (active, self.current) {
            (true, Some(e)) if e == epoch => Edge::None,
            (true, Some(_)) => {
                self.current = Some(epoch);
                Edge::ReplacedThenUp
            }
            (true, None) => {
                self.current = Some(epoch);
                Edge::Up
            }
            (false, Some(_)) => {
                self.current = None;
                Edge::Down
            }
            (false, None) => Edge::None,
        }
    }
}

async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

/// Runs `feed` until the transport is gone. Hooks run on this task, in event order.
pub async fn run_session_feed<S: SessionFeed>(handle: TransportHandle, mut feed: S) {
    let mut session = handle.subscribe_session();
    let mut push = handle.subscribe_push();
    let mut edge = SessionEdge::default();
    let (active, epoch) = {
        let s = session.borrow_and_update();
        (s.is_active(), s.epoch)
    };
    if edge.observe(active, epoch) == Edge::Up {
        feed.up(&handle).await;
    }
    loop {
        let deadline = feed.deadline();
        tokio::select! {
            changed = session.changed() => {
                if changed.is_err() {
                    feed.closed();
                    return;
                }
                let (active, epoch) = {
                    let s = session.borrow_and_update();
                    (s.is_active(), s.epoch)
                };
                match edge.observe(active, epoch) {
                    Edge::None => {}
                    Edge::Up => feed.up(&handle).await,
                    Edge::Down => feed.down(&handle, SessionDown::Left),
                    Edge::ReplacedThenUp => {
                        feed.down(&handle, SessionDown::Replaced);
                        feed.up(&handle).await;
                    }
                }
            }
            _ = until(deadline) => feed.on_deadline(&handle).await,
            () = feed.work() => {}
            msg = push.recv() => match msg {
                Ok(p) => feed.push(&handle, &p).await,
                Err(RecvError::Lagged(_)) => feed.lagged(&handle).await,
                Err(RecvError::Closed) => {
                    feed.closed();
                    return;
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_follow_the_session_number_not_just_the_state() {
        let mut e = SessionEdge::default();
        assert_eq!(e.observe(false, 0), Edge::None, "never up: nothing to take down");
        assert_eq!(e.observe(true, 1), Edge::Up);
        assert_eq!(e.observe(true, 1), Edge::None, "a repeated Active wake is not a new session");
        assert_eq!(e.observe(true, 2), Edge::ReplacedThenUp, "Wi-Fi -> USB without leaving Active");
        assert_eq!(e.observe(false, 2), Edge::Down);
        assert_eq!(e.observe(false, 2), Edge::None, "down is reported once");
        assert_eq!(e.observe(true, 3), Edge::Up);
        // A reconnect seen as a single wake (Active -> ... -> Active) is a replacement.
        assert_eq!(e.observe(true, 4), Edge::ReplacedThenUp);
    }
}
