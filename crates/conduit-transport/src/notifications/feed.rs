//! Drives a [`NotificationTracker`] from the tunnel: re-syncs on every new session (and when the
//! phone's listener binds or events were lost), retries a failed re-sync with backoff, tells the
//! Mac when its copy stopped being live, and classifies live pushes.

use super::tracker::{Decision, NotificationTracker};
use crate::manager::TransportHandle;
use crate::state::ConnectionState;
use conduit_protocol::{NotificationPushEvent, NotificationRecord, NotificationRef, NotificationSnapshot};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

/// First retry after a failed `notif.list`; doubles up to [`RESYNC_RETRY_MAX`].
pub const RESYNC_RETRY_INITIAL: Duration = Duration::from_millis(500);
pub const RESYNC_RETRY_MAX: Duration = Duration::from_secs(30);

/// Why the Mac's copy of the phone's notifications is no longer live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaleReason {
    /// The session ended; nothing more arrives until the next session re-syncs.
    Disconnected,
    /// Connected, but `notif.list` failed; it is retried with backoff.
    SyncFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedEvent {
    /// New or changed content that should alert.
    Toast(NotificationRecord),
    /// Recorded without alerting (historical, duplicate, ongoing, silent, or pre-sync).
    Changed(NotificationRecord),
    Removed(NotificationRef),
    /// A `notif.list` re-sync completed (never alerts). Makes the list live again when bound.
    Synced(NotificationSnapshot),
    /// The phone's notification listener connected or disconnected.
    Listener { bound: bool },
    /// The list stopped being live. Sent once per drop; a disconnect is only reported after a
    /// successful sync (there is nothing stale before that).
    Stale(StaleReason),
}

struct Feed<F> {
    handle: TransportHandle,
    tracker: NotificationTracker,
    sink: F,
    /// A sync succeeded at least once (so the Mac holds rows that can go stale).
    had_sync: bool,
    /// The last `Stale` sent since the last successful sync.
    stale: Option<StaleReason>,
    /// Pending re-sync retry: when, and the delay that produced it.
    retry: Option<(Instant, Duration)>,
}

impl<F: FnMut(FeedEvent)> Feed<F> {
    fn mark_stale(&mut self, reason: StaleReason) {
        if self.stale == Some(reason) || (reason == StaleReason::Disconnected && !self.had_sync) {
            return;
        }
        self.stale = Some(reason);
        (self.sink)(FeedEvent::Stale(reason));
    }

    async fn resync(&mut self) {
        match self.handle.notif_list().await {
            Ok(snap) => {
                let (_, toast) = self.tracker.apply_snapshot_with_toasts(&snap);
                // Rows posted after the session started whose push raced the list.
                let fresh: Vec<NotificationRecord> = toast.iter().filter_map(|&i| snap.records.get(i).cloned()).collect();
                self.had_sync = true;
                self.stale = None;
                self.retry = None;
                (self.sink)(FeedEvent::Synced(snap));
                for r in fresh {
                    (self.sink)(FeedEvent::Toast(r));
                }
            }
            Err(_) => {
                // Leaves the tracker unprimed (later pushes stay silent) until a retry succeeds.
                let delay = match self.retry {
                    Some((_, prev)) => (prev * 2).min(RESYNC_RETRY_MAX),
                    None => RESYNC_RETRY_INITIAL,
                };
                self.retry = Some((Instant::now() + delay, delay));
                self.mark_stale(StaleReason::SyncFailed);
            }
        }
    }

    /// A new session (or a lost event stream) starts a fresh re-sync with a fresh backoff. The
    /// session clock restarts too, so only posts racing this re-sync toast from its snapshot,
    /// never a backlog.
    async fn restart(&mut self) {
        begin_session(&mut self.tracker);
        self.retry = None;
        if self.handle.state() == ConnectionState::Active {
            self.resync().await;
        }
    }
}

/// Starts a tracker session stamped with the Mac's wall clock (no stamp if the clock is unusable).
fn begin_session(tracker: &mut NotificationTracker) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_millis()).ok());
    match now {
        Some(ms) => tracker.begin_session_at(ms),
        None => tracker.begin_session(),
    }
}

async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

/// Runs until the transport is gone. `sink` is called on the feed task, in event order.
pub async fn run_feed<F>(handle: TransportHandle, tracker: NotificationTracker, sink: F)
where
    F: FnMut(FeedEvent) + Send,
{
    let mut state = handle.subscribe_state();
    let mut push = handle.subscribe_push();
    let mut feed = Feed { handle, tracker, sink, had_sync: false, stale: None, retry: None };
    begin_session(&mut feed.tracker);
    if *state.borrow_and_update() == ConnectionState::Active {
        feed.resync().await;
    }
    loop {
        tokio::select! {
            changed = state.changed() => {
                if changed.is_err() {
                    // The transport is gone (client reset or unpair): whatever the Mac shows is stale.
                    feed.mark_stale(StaleReason::Disconnected);
                    return;
                }
                // Every observed change that lands on Active is a fresh session.
                let now = *state.borrow_and_update();
                if now == ConnectionState::Active {
                    feed.restart().await;
                } else {
                    feed.tracker.begin_session();
                    feed.retry = None;
                    feed.mark_stale(StaleReason::Disconnected);
                }
            }
            _ = until(feed.retry.map(|(at, _)| at)) => {
                if feed.handle.state() == ConnectionState::Active {
                    feed.resync().await;
                } else {
                    feed.retry = None;
                }
            }
            msg = push.recv() => match msg {
                Ok(p) => {
                    // Malformed or unrelated pushes are skipped (never logged: they carry content).
                    let Ok(Some(ev)) = NotificationPushEvent::from_push(&p) else { continue };
                    let decision = feed.tracker.apply_event(&ev);
                    match (ev, decision) {
                        (NotificationPushEvent::ListenerState { bound }, _) => {
                            (feed.sink)(FeedEvent::Listener { bound });
                            if bound {
                                // Rows posted while the listener was unbound are a backlog: silent.
                                begin_session(&mut feed.tracker);
                                feed.retry = None;
                                feed.resync().await;
                            }
                        }
                        (NotificationPushEvent::Removed(r), _) => (feed.sink)(FeedEvent::Removed(r)),
                        (NotificationPushEvent::Added(r) | NotificationPushEvent::Updated(r), d) => {
                            (feed.sink)(if d == Decision::Toast { FeedEvent::Toast(r) } else { FeedEvent::Changed(r) });
                        }
                    }
                }
                Err(RecvError::Lagged(_)) => feed.restart().await,
                Err(RecvError::Closed) => {
                    feed.mark_stale(StaleReason::Disconnected);
                    return;
                }
            },
        }
    }
}
