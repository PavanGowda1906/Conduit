//! Drives a [`NotificationTracker`] from the tunnel: re-syncs on every new session (and when the
//! phone's listener binds or events were lost) and classifies live pushes.

use super::tracker::{Decision, NotificationTracker};
use crate::manager::TransportHandle;
use crate::state::ConnectionState;
use conduit_protocol::{NotificationPushEvent, NotificationRecord, NotificationRef, NotificationSnapshot};
use tokio::sync::broadcast::error::RecvError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedEvent {
    /// New or changed content that should alert.
    Toast(NotificationRecord),
    /// Recorded without alerting (historical, duplicate, ongoing, or pre-sync).
    Changed(NotificationRecord),
    Removed(NotificationRef),
    /// A `notif.list` re-sync completed (never alerts).
    Synced(NotificationSnapshot),
    /// The phone's notification listener connected or disconnected.
    Listener { bound: bool },
}

async fn resync<F: FnMut(FeedEvent)>(handle: &TransportHandle, tracker: &mut NotificationTracker, sink: &mut F) {
    // A failed list leaves the session unprimed; the next session or listener event retries.
    if let Ok(snap) = handle.notif_list().await {
        tracker.apply_snapshot(&snap);
        sink(FeedEvent::Synced(snap));
    }
}

/// Runs until the transport is gone. `sink` is called on the feed task, in event order.
pub async fn run_feed<F>(handle: TransportHandle, mut tracker: NotificationTracker, mut sink: F)
where
    F: FnMut(FeedEvent) + Send,
{
    let mut state = handle.subscribe_state();
    let mut push = handle.subscribe_push();
    tracker.begin_session();
    if *state.borrow_and_update() == ConnectionState::Active {
        resync(&handle, &mut tracker, &mut sink).await;
    }
    loop {
        tokio::select! {
            changed = state.changed() => {
                if changed.is_err() {
                    return;
                }
                // Every observed change that lands on Active is a fresh session.
                let now = *state.borrow_and_update();
                tracker.begin_session();
                if now == ConnectionState::Active {
                    resync(&handle, &mut tracker, &mut sink).await;
                }
            }
            msg = push.recv() => match msg {
                Ok(p) => {
                    // Malformed or unrelated pushes are skipped (never logged: they carry content).
                    let Ok(Some(ev)) = NotificationPushEvent::from_push(&p) else { continue };
                    let decision = tracker.apply_event(&ev);
                    match (ev, decision) {
                        (NotificationPushEvent::ListenerState { bound }, _) => {
                            sink(FeedEvent::Listener { bound });
                            if bound {
                                resync(&handle, &mut tracker, &mut sink).await;
                            }
                        }
                        (NotificationPushEvent::Removed(r), _) => sink(FeedEvent::Removed(r)),
                        (NotificationPushEvent::Added(r) | NotificationPushEvent::Updated(r), d) => {
                            sink(if d == Decision::Toast { FeedEvent::Toast(r) } else { FeedEvent::Changed(r) });
                        }
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    tracker.begin_session();
                    if handle.state() == ConnectionState::Active {
                        resync(&handle, &mut tracker, &mut sink).await;
                    }
                }
                Err(RecvError::Closed) => return,
            },
        }
    }
}
