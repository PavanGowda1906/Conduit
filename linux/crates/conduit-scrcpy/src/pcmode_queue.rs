//! Window actions reach the phone one at a time, in the order they were asked for: a focus must
//! land before the resize that follows it. One queue per PC Mode session.
//!
//! Every action has a time limit ([`ActionQueue::ask_phone`]). When the phone does not answer one, those
//! that wait are dropped too: they would run into the same silence one after the other, and buttons
//! would seem stuck for as long as that takes.
//!
//! A click that makes a waiting one pointless replaces it ([`ActionSlot`]), so a slow link never
//! plays back a series of old focus changes. Closing the queue drops what waits (R-32), and
//! [`ActionQueue::close_and_wait`] lets the action that is on its way finish, so that it cannot
//! land after the clean-up that follows.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::{oneshot, watch, Notify};
use tokio::task::JoinHandle;

use crate::error::PhoneError;

/// Answers whether the phone reacted.
type Job = Pin<Box<dyn Future<Output = bool> + Send>>;

/// Actions of the same kind replace each other while they wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionSlot {
    /// Which window, or the desktop, is in front.
    Front,
    /// Opening one app (by package).
    Launch(String),
}

struct Pending {
    slot: Option<ActionSlot>,
    job: Job,
}

struct Shared {
    /// `None` once closed.
    waiting: Mutex<Option<VecDeque<Pending>>>,
    wake: Notify,
}

impl Shared {
    fn waiting(&self) -> MutexGuard<'_, Option<VecDeque<Pending>>> {
        self.waiting.lock().unwrap_or_else(|p| p.into_inner())
    }
}

pub struct ActionQueue {
    rt: Handle,
    shared: Arc<Shared>,
    busy: watch::Receiver<bool>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl ActionQueue {
    /// Starts the queue on `rt`.
    pub fn new(rt: &Handle) -> ActionQueue {
        let shared = Arc::new(Shared {
            waiting: Mutex::new(Some(VecDeque::new())),
            wake: Notify::new(),
        });
        let (busy_tx, busy) = watch::channel(false);
        let worker = rt.spawn(work(Arc::clone(&shared), busy_tx));
        ActionQueue {
            rt: rt.clone(),
            shared,
            busy,
            worker: Mutex::new(Some(worker)),
        }
    }

    /// Runs `action` after everything asked for before it. The receiver gets its result, or an
    /// error when it was replaced or dropped before it began.
    pub fn push<T, F>(&self, slot: Option<ActionSlot>, action: F) -> oneshot::Receiver<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        self.add(slot, Box::pin(async move {
            let _ = tx.send(action.await);
            true
        }));
        rx
    }

    /// [`push`](Self::push) for something the phone must do within `limit`. Without an answer by then
    /// it fails with a timeout, and what waits behind it is dropped.
    pub fn ask_phone<T, F>(
        &self,
        slot: Option<ActionSlot>,
        limit: Duration,
        action: F,
    ) -> oneshot::Receiver<Result<T, PhoneError>>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, PhoneError>> + Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        self.add(slot, Box::pin(async move {
            let r = within(limit, action).await;
            let answered = !matches!(r, Err(PhoneError::Adb(conduit_adb::AdbError::Timeout)));
            let _ = tx.send(r);
            answered
        }));
        rx
    }

    fn add(&self, slot: Option<ActionSlot>, job: Job) {
        if let Some(q) = self.shared.waiting().as_mut() {
            if slot.is_some() {
                q.retain(|p| p.slot != slot);
            }
            q.push_back(Pending { slot, job });
        }
        self.shared.wake.notify_one();
    }

    /// An action runs or waits.
    pub fn is_busy(&self) -> bool {
        *self.busy.borrow()
            || self
                .shared
                .waiting()
                .as_ref()
                .is_some_and(|q| !q.is_empty())
    }

    /// Drops the actions that wait; later ones are refused. The one on its way goes on.
    pub fn close(&self) {
        // The jobs are dropped outside the lock.
        let dropped = self.shared.waiting().take();
        drop(dropped);
        self.shared.wake.notify_one();
    }

    /// [`close`](Self::close), then waits for the action on its way; after `limit` it is
    /// cancelled.
    pub async fn close_and_wait(&self, limit: Duration) {
        self.close();
        let worker = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take();
        let Some(mut worker) = worker else { return };
        // On the runtime, so callers on another executor (the GLib main loop) can await it.
        let wait = self.rt.spawn(async move {
            if tokio::time::timeout(limit, &mut worker).await.is_err() {
                worker.abort();
            }
        });
        let _ = wait.await;
    }
}

impl Drop for ActionQueue {
    fn drop(&mut self) {
        self.close();
    }
}

/// `action`, or a timeout error after `limit`.
pub async fn within<T>(
    limit: Duration,
    action: impl Future<Output = Result<T, PhoneError>>,
) -> Result<T, PhoneError> {
    tokio::time::timeout(limit, action)
        .await
        .unwrap_or(Err(PhoneError::Adb(conduit_adb::AdbError::Timeout)))
}

async fn work(shared: Arc<Shared>, busy: watch::Sender<bool>) {
    loop {
        let next = match shared.waiting().as_mut() {
            Some(q) => q.pop_front(),
            None => return,
        };
        match next {
            Some(p) => {
                busy.send_replace(true);
                if !p.job.await {
                    // Dropped outside the lock.
                    let late = shared.waiting().as_mut().map(std::mem::take);
                    drop(late);
                }
                busy.send_replace(false);
            }
            None => shared.wake.notified().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    type Log = Arc<Mutex<Vec<u32>>>;

    fn note(log: &Log, n: u32) -> impl Future<Output = u32> + Send + 'static {
        let log = Arc::clone(log);
        async move {
            log.lock().unwrap().push(n);
            n
        }
    }

    /// Blocks the queue until the sender is used or dropped.
    fn block(q: &ActionQueue) -> (oneshot::Sender<()>, oneshot::Receiver<()>) {
        let (tx, rx) = oneshot::channel::<()>();
        let done = q.push(None, async move {
            let _ = rx.await;
        });
        (tx, done)
    }

    #[tokio::test]
    async fn actions_run_in_order_and_newer_ones_replace_waiting_ones() {
        let q = ActionQueue::new(&Handle::current());
        let log = Log::default();
        let (go, first) = block(&q);
        let front = || Some(ActionSlot::Front);
        let old = q.push(front(), note(&log, 1));
        let close = q.push(None, note(&log, 2));
        let app = q.push(Some(ActionSlot::Launch("a.b".into())), note(&log, 3));
        let new = q.push(front(), note(&log, 4));
        assert!(q.is_busy());
        let _ = go.send(());
        assert!(first.await.is_ok());
        assert!(old.await.is_err(), "replaced");
        assert_eq!(new.await, Ok(4));
        assert_eq!((close.await, app.await), (Ok(2), Ok(3)));
        assert_eq!(*log.lock().unwrap(), [2, 3, 4]);
        // The next one starts at once.
        assert_eq!(q.push(None, async { 5 }).await, Ok(5));
    }

    #[tokio::test]
    async fn closing_drops_what_waits_and_lets_the_running_action_finish() {
        let q = ActionQueue::new(&Handle::current());
        let log = Log::default();
        let finished = Arc::new(AtomicU32::new(0));
        let f = Arc::clone(&finished);
        let running = q.push(None, async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            f.store(1, Ordering::SeqCst);
        });
        let waiting = q.push(None, note(&log, 2));
        tokio::time::sleep(Duration::from_millis(20)).await;
        q.close_and_wait(Duration::from_secs(5)).await;
        assert_eq!(finished.load(Ordering::SeqCst), 1);
        assert!(running.await.is_ok());
        assert!(waiting.await.is_err());
        assert!(q.push(None, note(&log, 3)).await.is_err(), "closed");
        assert!(log.lock().unwrap().is_empty());
        assert!(!q.is_busy());
        q.close_and_wait(Duration::ZERO).await;
    }

    #[tokio::test]
    async fn a_silent_phone_holds_nothing_up() {
        let q = ActionQueue::new(&Handle::current());
        let limit = Duration::from_millis(60);
        let begun = std::time::Instant::now();
        let first = q.ask_phone(None, limit, std::future::pending::<Result<(), PhoneError>>());
        let waiting: Vec<_> = (0..20)
            .map(|_| q.ask_phone(None, limit, std::future::pending::<Result<(), PhoneError>>()))
            .collect();
        let timed_out = |r| matches!(r, Ok(Err(PhoneError::Adb(conduit_adb::AdbError::Timeout))));
        assert!(timed_out(first.await));
        for w in waiting {
            assert!(w.await.is_err(), "dropped");
        }
        assert!(begun.elapsed() < limit * 5, "{:?}", begun.elapsed());
        // The phone is back: the next one runs at once. Its refusal is an answer.
        let refused = q.ask_phone(None, limit, async { Err::<(), _>(PhoneError::Refused("no".into())) });
        let after = q.ask_phone(None, limit, async { Ok(5) });
        assert!(matches!(refused.await, Ok(Err(PhoneError::Refused(_)))));
        assert!(matches!(after.await, Ok(Ok(5))));
    }

    #[tokio::test]
    async fn a_hung_action_is_cancelled() {
        let q = ActionQueue::new(&Handle::current());
        let (_never, hung) = block(&q);
        tokio::time::sleep(Duration::from_millis(20)).await;
        q.close_and_wait(Duration::from_millis(50)).await;
        assert!(hung.await.is_err());
    }
}
