//! The panel's stand-in while Conduit's window is not in front: one quiet desktop notification that is brought up to
//! date in place. Linux has no window that floats without taking the focus everywhere, so the notification server is
//! the floating surface, as for phone alerts.

use super::{words, Transfers};
use conduit_platform::notify::{Alert, Notifier, NotifierEvent, Urgency, DEFAULT_ACTION};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Servers draw every update, so not at the panel's pace.
const PACE: Duration = Duration::from_secs(1);
/// It goes away by itself this long after the last update, so none is left behind when Conduit ends.
const LASTS: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    title: String,
    body: String,
    percent: u8,
}

#[derive(Default)]
pub struct Progress {
    /// The notification that is up, or 0.
    id: Cell<u32>,
    shown: RefCell<Option<Shown>>,
    at: Cell<Option<Instant>>,
    /// One is on its way to the server.
    busy: Cell<bool>,
    /// The server took it away (dismissed, clicked, or its time was up): it stays away until these transfers end or
    /// the window comes to the front. The panel is not closed by that: a click on it is meant to show the window.
    gone: Cell<bool>,
    listening: Cell<bool>,
}

/// What it says; `None` when it should not be up. A share's result has a notification of its own.
fn wanted(m: &super::Monitor, in_front: bool, private: bool) -> Option<Shown> {
    if in_front || !m.is_visible() || m.rows.is_empty() || (m.running().next().is_none() && m.receipt.is_some()) {
        return None;
    }
    let h = words::pill(m);
    let title = if h.title_is_name && private { "1 file".to_owned() } else { h.title };
    Some(Shown { title, body: format!("{} · {}", h.trailing, h.detail), percent: (h.fraction * 100.0) as u8 })
}

/// Whether it is time for the server to hear of `next`.
fn is_due(shown: Option<&Shown>, next: &Shown, since: Option<Duration>) -> bool {
    match shown {
        None => true,
        Some(s) if s == next => since.is_none_or(|s| s >= LASTS / 2),
        // It ended, or something else moves now: said at once.
        Some(s) => s.title != next.title || since.is_none_or(|s| s >= PACE),
    }
}

impl Progress {
    fn unless_gone(&self, next: Option<Shown>) -> Option<Shown> {
        if next.is_none() {
            self.gone.set(false);
        }
        next.filter(|_| !self.gone.get())
    }

    pub(super) fn follow(&self, t: &Rc<Transfers>) {
        let Some(n) = t.handoff.notifier() else { return };
        let next = t.with(|m| wanted(m, t.window_in_front(), super::is_private()));
        let Some(next) = self.unless_gone(next) else { return self.take_down(t, &n) };
        self.listen(t, &n);
        if self.busy.get() || !is_due(self.shown.borrow().as_ref(), &next, self.at.get().map(|a| a.elapsed())) {
            return;
        }
        self.busy.set(true);
        self.at.set(Some(Instant::now()));
        self.shown.replace(Some(next.clone()));
        let alert = Alert {
            app_name: "Conduit".into(),
            summary: next.title,
            body: next.body,
            actions: vec![(DEFAULT_ACTION.to_owned(), "Open Conduit".to_owned())],
            urgency: Urgency::Low,
            replaces_id: self.id.get(),
            expire_timeout_ms: LASTS.as_millis() as i32,
            progress: Some(next.percent),
            ..Alert::default()
        };
        let weak = Rc::downgrade(t);
        t.ctx.hub.spawn(async move { n.show(&alert).await.ok() }, move |id: Option<u32>| {
            let Some(t) = weak.upgrade() else { return };
            t.desktop.busy.set(false);
            t.desktop.id.set(id.unwrap_or(0));
            // It may have ended meanwhile.
            t.desktop.follow(&t);
        });
    }

    fn take_down(&self, t: &Rc<Transfers>, n: &Arc<Notifier>) {
        if self.busy.get() {
            return;
        }
        self.shown.replace(None);
        let id = self.id.replace(0);
        if id != 0 {
            let n = Arc::clone(n);
            t.ctx.hub.spawn(async move { n.close(id).await.is_ok() }, |_| {});
        }
    }

    fn listen(&self, t: &Rc<Transfers>, n: &Arc<Notifier>) {
        if self.listening.replace(true) {
            return;
        }
        let mut rx = n.events();
        let weak = Rc::downgrade(t);
        glib::spawn_future_local(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let ev = match rx.recv().await {
                    Ok(ev) => ev,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                };
                let Some(t) = weak.upgrade() else { return };
                let d = &t.desktop;
                if matches!(ev, NotifierEvent::Closed { id } if id != 0 && id == d.id.get()) {
                    d.id.set(0);
                    d.shown.replace(None);
                    d.gone.set(true);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::monitor::tests::{receipt, row, List};
    use super::super::monitor::{FileState, Monitor};
    use super::*;

    #[test]
    fn it_is_up_only_while_the_window_is_not_in_front() {
        let feed = List::default();
        let mut m = Monitor::default();
        assert_eq!(wanted(&m, false, false), None);
        m.apply(vec![row(1, 25, 100, FileState::Running)], 0.0, 0, &feed);
        assert_eq!(wanted(&m, true, false), None);
        let s = wanted(&m, false, false).expect("shown");
        assert_eq!((s.title.as_str(), s.body.as_str(), s.percent), ("f1.bin", "25% · Starting", 25));
        assert_eq!(wanted(&m, false, true).expect("shown").title, "1 file", "Privacy Blur hides the name");
        m.apply(vec![row(1, 100, 100, FileState::Done)], 1.0, 1, &feed);
        assert_eq!(wanted(&m, false, false).expect("shown").title, "Transfer finished");
        // A share's result says it itself.
        m.show_receipt(receipt(&["/d/a"], 1, None), &feed);
        assert_eq!(wanted(&m, false, false), None);
    }

    #[test]
    fn a_closed_one_stays_away() {
        let mut m = Monitor::default();
        m.apply(vec![row(1, 25, 100, FileState::Running)], 0.0, 0, &List::default());
        m.close();
        assert_eq!(wanted(&m, false, false), None);
    }

    #[test]
    fn a_dismissed_one_comes_back_only_for_the_next_transfers() {
        let mut m = Monitor::default();
        m.apply(vec![row(1, 25, 100, FileState::Running)], 0.0, 0, &List::default());
        let up = || wanted(&m, false, false);
        let p = Progress::default();
        assert!(p.unless_gone(up()).is_some());
        p.gone.set(true);
        assert!(p.unless_gone(up()).is_none() && p.unless_gone(up()).is_none());
        assert!(m.is_visible(), "the panel is not closed by it");
        assert!(p.unless_gone(wanted(&m, true, false)).is_none(), "the window is in front");
        assert!(p.unless_gone(up()).is_some());
    }

    #[test]
    fn the_server_hears_once_a_second_and_at_once_when_it_ends() {
        let s = |title: &str, percent| Shown { title: title.into(), body: String::new(), percent };
        let (a, b, end) = (s("a", 1), s("a", 2), s("Transfer finished", 100));
        assert!(is_due(None, &a, None));
        assert!(!is_due(Some(&a), &a, Some(PACE)) && is_due(Some(&a), &a, Some(LASTS / 2)), "kept up while it stalls");
        assert!(!is_due(Some(&a), &b, Some(PACE / 2)) && is_due(Some(&a), &b, Some(PACE)));
        assert!(is_due(Some(&b), &end, Some(Duration::ZERO)));
    }
}
