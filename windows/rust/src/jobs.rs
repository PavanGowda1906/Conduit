//! Work the user can cancel (file transfers), by the id the UI gave it. Not exposed to Dart.

use crate::api::types::{BridgeError, ErrorKind};
use crate::core::runtime;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use tokio::task::AbortHandle;

fn jobs() -> MutexGuard<'static, HashMap<String, AbortHandle>> {
    static JOBS: OnceLock<Mutex<HashMap<String, AbortHandle>>> = OnceLock::new();
    JOBS.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `job` until it ends or [`cancel`] is called with its id; then everything it held is dropped.
pub(crate) async fn run<T, F>(id: String, job: F) -> Result<T, BridgeError>
where
    T: Send + 'static,
    F: Future<Output = Result<T, BridgeError>> + Send + 'static,
{
    let task = {
        let mut all = jobs();
        if all.contains_key(&id) {
            return Err(BridgeError::new(ErrorKind::Conflict, "already running"));
        }
        let task = runtime()?.spawn(job);
        all.insert(id.clone(), task.abort_handle());
        task
    };
    let result = task.await;
    jobs().remove(&id);
    match result {
        Ok(r) => r,
        Err(e) if e.is_cancelled() => Err(BridgeError::new(ErrorKind::Cancelled, "cancelled")),
        Err(_) => Err(BridgeError::platform("task failed")),
    }
}

/// Nothing happens when it has ended already.
pub(crate) fn cancel(id: &str) {
    if let Some(job) = jobs().get(id) {
        job.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn cancelling_drops_what_the_job_held() {
        struct Held(std::sync::Arc<std::sync::atomic::AtomicBool>);
        impl Drop for Held {
            fn drop(&mut self) {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let held = Held(dropped.clone());
        let job = tokio::spawn(run("job-a".into(), async move {
            let _held = held;
            tokio::time::sleep(Duration::from_secs(60)).await;
            Ok(())
        }));
        while !jobs().contains_key("job-a") {
            tokio::task::yield_now().await;
        }
        let twice = run("job-a".into(), async { Ok(()) }).await;
        assert_eq!(twice.expect_err("running").kind, ErrorKind::Conflict);
        cancel("job-a");
        assert_eq!(job.await.expect("joined").expect_err("cancelled").kind, ErrorKind::Cancelled);
        assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(run("job-a".into(), async { Ok(1) }).await.expect("the id is free again"), 1);
    }
}
