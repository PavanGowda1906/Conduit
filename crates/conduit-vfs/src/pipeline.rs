//! In-task request pipelining and cancellation helpers shared by the transfer paths.
//!
//! [`Window`] keeps up to `cap` requests in flight inside the calling task (no `tokio::spawn`),
//! so dropping the caller cancels every request with it. Each request is polled once as it is
//! pushed: tunnel calls enqueue their frame on that first poll, so requests reach the phone in
//! push order (the phone rejects out-of-sequence `vfs.write_chunk`s). Results come back in
//! push order too.

use std::collections::VecDeque;
use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::task::{JoinError, JoinHandle};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

enum Slot<'a, T> {
    Running(BoxFuture<'a, T>),
    Done(T),
}

/// Ordered window of in-flight requests.
pub struct Window<'a, T> {
    slots: VecDeque<Slot<'a, T>>,
    cap: usize,
}

impl<'a, T> Window<'a, T> {
    pub fn new(cap: usize) -> Self {
        Self { slots: VecDeque::new(), cap: cap.max(1) }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.slots.len() >= self.cap
    }

    /// Adds a request behind the others and polls it once, so it is dispatched before any
    /// request pushed later.
    pub async fn push(&mut self, fut: BoxFuture<'a, T>) {
        let mut fut = fut;
        let first = poll_fn(|cx| Poll::Ready(fut.as_mut().poll(cx))).await;
        self.slots.push_back(match first {
            Poll::Ready(v) => Slot::Done(v),
            Poll::Pending => Slot::Running(fut),
        });
    }

    /// The oldest request's result (`None` when empty). Later requests keep progressing while
    /// this waits.
    pub async fn next(&mut self) -> Option<T> {
        poll_fn(|cx| self.poll_next(cx)).await
    }

    fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Option<T>> {
        for slot in self.slots.iter_mut() {
            if let Slot::Running(f) = slot {
                if let Poll::Ready(v) = f.as_mut().poll(cx) {
                    *slot = Slot::Done(v);
                }
            }
        }
        if matches!(self.slots.front(), Some(Slot::Done(_))) {
            if let Some(Slot::Done(v)) = self.slots.pop_front() {
                return Poll::Ready(Some(v));
            }
        }
        if self.slots.is_empty() {
            Poll::Ready(None)
        } else {
            Poll::Pending
        }
    }
}

/// A spawned task that is aborted when this handle is dropped, so work started for a caller
/// stops when the caller is cancelled. Awaiting it yields the task's `JoinError` on a panic
/// (unwinding is kept; never `panic = "abort"`).
pub struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> AbortOnDrop<T> {
    pub fn new(handle: JoinHandle<T>) -> Self {
        Self(handle)
    }
}

impl<T> Future for AbortOnDrop<T> {
    type Output = Result<T, JoinError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0).poll(cx)
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn window_dispatches_in_push_order_and_returns_in_order() {
        let dispatched = Arc::new(Mutex::new(Vec::new()));
        let live = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let mut w: Window<'_, usize> = Window::new(3);
        let mut out = Vec::new();
        for i in 0..10usize {
            if w.is_full() {
                out.push(w.next().await.expect("result"));
            }
            let (d, l, p) = (Arc::clone(&dispatched), Arc::clone(&live), Arc::clone(&peak));
            w.push(Box::pin(async move {
                d.lock().expect("d").push(i);
                let now = l.fetch_add(1, Ordering::SeqCst) + 1;
                p.fetch_max(now, Ordering::SeqCst);
                // Later requests finish first.
                tokio::time::sleep(Duration::from_millis(20 - i as u64)).await;
                l.fetch_sub(1, Ordering::SeqCst);
                i
            }))
            .await;
        }
        while let Some(v) = w.next().await {
            out.push(v);
        }
        assert_eq!(out, (0..10).collect::<Vec<_>>());
        assert_eq!(*dispatched.lock().expect("d"), (0..10).collect::<Vec<_>>());
        let peak = peak.load(Ordering::SeqCst);
        assert!(peak > 1 && peak <= 3, "peak {peak}");
        assert!(w.is_empty() && w.next().await.is_none());
    }

    struct SetOnDrop(Arc<AtomicUsize>);
    impl Drop for SetOnDrop {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn dropping_the_window_cancels_its_requests() {
        let dropped = Arc::new(AtomicUsize::new(0));
        let mut w: Window<'_, ()> = Window::new(2);
        for _ in 0..2 {
            let g = SetOnDrop(Arc::clone(&dropped));
            w.push(Box::pin(async move {
                let _g = g;
                std::future::pending::<()>().await;
            }))
            .await;
        }
        assert!(tokio::time::timeout(Duration::from_millis(10), w.next()).await.is_err());
        drop(w);
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn abort_on_drop_cancels_the_task_and_keeps_join_errors() {
        let dropped = Arc::new(AtomicUsize::new(0));
        let g = SetOnDrop(Arc::clone(&dropped));
        let task = AbortOnDrop::new(tokio::spawn(async move {
            let _g = g;
            std::future::pending::<()>().await;
        }));
        drop(task);
        for _ in 0..100 {
            if dropped.load(Ordering::SeqCst) == 1 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(dropped.load(Ordering::SeqCst), 1, "aborted with its caller");

        assert_eq!(AbortOnDrop::new(tokio::spawn(async { 7 })).await.expect("join"), 7);
        let d = Arc::clone(&dropped);
        let panicked = AbortOnDrop::new(tokio::spawn(async move {
            if d.load(Ordering::SeqCst) > 0 {
                panic!("boom");
            }
        }))
        .await;
        assert!(panicked.is_err_and(|e| e.is_panic()), "a panic unwinds into a JoinError");
    }
}
