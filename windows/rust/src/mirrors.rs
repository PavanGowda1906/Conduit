//! The scrcpy windows that are open, by the id the UI gave them. Not exposed to Dart.

use crate::core::runtime;
use conduit_host::{proc, winmgmt};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

#[derive(Default)]
struct Running {
    pid: Option<u32>,
    stop: bool,
    recording: bool,
}

fn running() -> MutexGuard<'static, HashMap<String, Running>> {
    static RUNNING: OnceLock<Mutex<HashMap<String, Running>>> = OnceLock::new();
    RUNNING.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// `false`: that id is in use.
pub(crate) fn add(id: &str, recording: bool) -> bool {
    let mut all = running();
    if all.contains_key(id) {
        return false;
    }
    all.insert(id.to_owned(), Running { recording, ..Running::default() });
    true
}

/// Whether it was asked to stop before it ran.
pub(crate) fn stopped(id: &str) -> bool {
    running().get(id).is_none_or(|r| r.stop)
}

/// Its process runs now; closed at once when that was asked for meanwhile.
pub(crate) fn has_started(id: &str, pid: u32) {
    let stop = match running().get_mut(id) {
        Some(r) => {
            r.pid = Some(pid);
            r.stop
        }
        None => true,
    };
    if stop {
        close(pid, false);
    }
}

/// The ids of those whose window is open, and whether it is in front.
pub(crate) fn windows() -> Vec<(String, bool)> {
    let pids: Vec<(String, u32)> = running().iter().filter_map(|(id, r)| Some((id.clone(), r.pid?))).collect();
    let open = winmgmt::windows_of(&pids.iter().map(|p| p.1).collect::<Vec<_>>());
    pids.into_iter().filter(|(_, pid)| open.iter().any(|w| w.pid == *pid)).map(|(id, pid)| (id, open.iter().any(|w| w.pid == pid && w.foreground))).collect()
}

/// To the front. `false`: it has no window.
pub(crate) fn focus(id: &str) -> bool {
    let Some(pid) = running().get(id).and_then(|r| r.pid) else { return false };
    winmgmt::windows_of(&[pid]).first().is_some_and(|w| {
        winmgmt::focus(w.hwnd);
        true
    })
}

pub(crate) fn remove(id: &str) {
    running().remove(id);
}

/// Closing its window lets it finish a recording; it is ended only when it does not react.
fn close(pid: u32, recording: bool) {
    let grace = Duration::from_secs(if recording { 15 } else { 3 });
    if let Ok(rt) = runtime() {
        rt.spawn_blocking(move || proc::graceful_stop(pid, grace));
    }
}

pub(crate) fn stop(id: &str) {
    let to_close = {
        let mut all = running();
        let Some(r) = all.get_mut(id) else { return };
        if std::mem::replace(&mut r.stop, true) {
            return;
        }
        r.pid.map(|p| (p, r.recording))
    };
    if let Some((pid, recording)) = to_close {
        close(pid, recording);
    }
}

/// Closes all of them and waits, so that recordings are complete.
pub(crate) async fn stop_all() {
    let ids: Vec<String> = running().keys().cloned().collect();
    for id in ids {
        stop(&id);
    }
    for _ in 0..160 {
        if running().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_window_per_id_and_a_stop_before_it_runs_counts() {
        assert!(add("t1", false) && !add("t1", false));
        assert!(!stopped("t1"));
        stop("t1");
        assert!(stopped("t1"));
        remove("t1");
        assert!(stopped("t1") && add("t1", true));
        remove("t1");
    }
}
