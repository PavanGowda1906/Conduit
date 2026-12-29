//! The external engine of PC Mode: a scrcpy process with its own window, behind
//! [`DesktopDisplay`]. scrcpy cannot resize its display while it runs, and its output is the only
//! sign of life, so [`Scrcpy`] forwards the process events of `SessionKey::Desktop` here.

use super::super::Scrcpy;
use conduit_scrcpy::config::window_title;
use conduit_scrcpy::output::VirtualDisplayInfo;
use conduit_scrcpy::pcmode_session::{DesktopDisplay, DisplayEvent, DisplayEvents, DisplayStart, LocalFuture};
use conduit_scrcpy::{ScrcpyConfig, ScrcpyMode, SessionKey};
use std::cell::{Cell, RefCell};
use std::rc::Weak;

pub struct ExternalDisplay {
    owner: Weak<Scrcpy>,
    /// The running session's events; `None` once it was told to stop.
    events: RefCell<Option<DisplayEvents>>,
    /// Resolves when a start that nobody awaits any more has an answer.
    starting: RefCell<Option<async_channel::Receiver<()>>>,
    pid: Cell<Option<u32>>,
}

impl ExternalDisplay {
    pub fn new(owner: Weak<Scrcpy>) -> ExternalDisplay {
        ExternalDisplay { owner, events: RefCell::new(None), starting: RefCell::new(None), pid: Cell::new(None) }
    }

    /// The scrcpy process, so the window placer can tell its window from an App Window.
    pub fn pid(&self) -> Option<u32> {
        self.pid.get()
    }

    pub fn opened(&self, pid: u32) {
        self.pid.set(Some(pid));
    }

    /// scrcpy printed its display line. Lines of a process that was replaced are ignored.
    pub fn display_ready(&self, info: VirtualDisplayInfo) {
        let Some(owner) = self.owner.upgrade() else { return };
        let current = owner.manager.borrow().as_ref().and_then(|(_, _, m)| m.virtual_display(&SessionKey::Desktop));
        if current == Some(info) {
            self.send(DisplayEvent::Ready(info));
        }
    }

    /// The scrcpy process is gone. `requested`: Conduit ended it (this engine then expects it, or
    /// the phone was switched away), so there is nothing to explain.
    pub fn exited(&self, requested: bool) {
        self.pid.set(None);
        let message = if requested {
            None
        } else {
            self.owner.upgrade().and_then(|o| o.exit_message(&SessionKey::Desktop))
        };
        self.send(DisplayEvent::Exited { message });
        self.events.borrow_mut().take();
    }

    fn send(&self, e: DisplayEvent) {
        if let Some(events) = self.events.borrow().as_ref() {
            events.send(e);
        }
    }
}

impl DesktopDisplay for ExternalDisplay {
    fn start(&self, start: DisplayStart, events: DisplayEvents) -> LocalFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let owner = self.owner.upgrade().ok_or("Conduit is closing")?;
            *self.events.borrow_mut() = Some(events);
            let config = ScrcpyConfig::new(ScrcpyMode::Desktop(start.options)).with_title(window_title::PC_MODE);
            let (tx, rx) = async_channel::bounded(1);
            // Closed (by dropping it) after the answer, also when this future is gone by then.
            let (done, starting) = async_channel::bounded::<()>(1);
            *self.starting.borrow_mut() = Some(starting);
            owner.start_session(SessionKey::Desktop, config, start.serial, move |r| {
                let _ = tx.try_send(r);
                drop(done);
            });
            let r = rx.recv().await.unwrap_or_else(|_| Err("The window did not open".into()));
            match r {
                Ok(pid) => {
                    let me = self.owner.clone();
                    owner.opened(SessionKey::Desktop, pid, move |pid| {
                        if let Some(o) = me.upgrade() {
                            o.pcmode.window_opened(pid);
                        }
                    });
                    Ok(())
                }
                Err(e) => {
                    self.events.borrow_mut().take();
                    Err(e)
                }
            }
        })
    }

    fn stop(&self) -> LocalFuture<'_, ()> {
        Box::pin(async move {
            self.events.borrow_mut().take();
            // A process that is just being spawned has to exist before it can be stopped.
            let starting = self.starting.borrow_mut().take();
            if let Some(rx) = starting {
                let _ = rx.recv().await;
            }
            if let Some(owner) = self.owner.upgrade() {
                let (tx, rx) = async_channel::bounded::<()>(1);
                owner.stop_then(SessionKey::Desktop, move |_| drop(tx));
                let _ = rx.recv().await;
            }
            self.pid.set(None);
        })
    }
}
