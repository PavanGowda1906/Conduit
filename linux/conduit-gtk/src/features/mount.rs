//! The phone's files as a FUSE mount (Linux counterpart of `MountManager.swift`).
//!
//! "Mount" serves the core's VFS (`ConduitClient::vfs_backend`, the same 2 s cache as the
//! Files page) at `$XDG_RUNTIME_DIR/conduit/<device>` through `conduit_fuse::PhoneMount`.
//! Mounting and unmounting run on the hub's blocking pool (unmount can wait seconds for a busy
//! mount). When the tunnel drops, the mount is released [`UNMOUNT_DELAY`] later unless the
//! session came back; a mount released that way comes back by itself with the next session.
//! A client reset (unpair, re-pair) unmounts at once. Nothing here logs file names.

use crate::client::HubEvent;
use crate::features::Observers;
use crate::state::Changes;
use crate::ui::Ctx;
use conduit_fuse::{MountError, PhoneMount};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// Grace after the tunnel drops before the mount is released.
pub const UNMOUNT_DELAY: Duration = Duration::from_secs(2);

/// Where the mount stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MountStatus {
    Unmounted,
    Mounting,
    Mounted(PathBuf),
    Unmounting,
}

/// What a tunnel change means for the mount (pure, for tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MountAction {
    None,
    /// Start the release timer.
    ScheduleUnmount,
    /// The session is back: drop the timer.
    CancelUnmount,
    /// Mount again (released by a drop earlier).
    Remount,
}

pub fn on_session(active: bool, mounted: bool, timer_pending: bool, resume: bool) -> MountAction {
    match (active, mounted) {
        (false, true) if !timer_pending => MountAction::ScheduleUnmount,
        (true, _) if timer_pending => MountAction::CancelUnmount,
        (true, false) if resume => MountAction::Remount,
        _ => MountAction::None,
    }
}

pub struct MountManager {
    ctx: Ctx,
    mount: RefCell<Option<PhoneMount>>,
    status: RefCell<MountStatus>,
    error: RefCell<Option<String>>,
    timer: RefCell<Option<glib::SourceId>>,
    /// Released by a tunnel drop: mount again on the next session.
    resume: Cell<bool>,
    pub changed: Observers,
}

impl MountManager {
    pub fn start(ctx: &Ctx) -> Rc<Self> {
        let this = Rc::new(Self {
            ctx: ctx.clone(),
            mount: RefCell::new(None),
            status: RefCell::new(MountStatus::Unmounted),
            error: RefCell::new(None),
            timer: RefCell::new(None),
            resume: Cell::new(false),
            changed: Observers::default(),
        });
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            if let (Some(this), HubEvent::ClientChanged(false)) = (weak.upgrade(), ev) {
                this.resume.set(false);
                this.cancel_timer();
                this.unmount();
            }
        });
        let weak = Rc::downgrade(&this);
        ctx.state.listen(move |d, ch| {
            if !ch.contains(Changes::SESSION) {
                return;
            }
            let Some(this) = weak.upgrade() else { return };
            let mounted = this.mount.borrow().is_some();
            let pending = this.timer.borrow().is_some();
            match on_session(d.is_active(), mounted, pending, this.resume.get()) {
                MountAction::None => {}
                MountAction::ScheduleUnmount => this.schedule_unmount(),
                MountAction::CancelUnmount => this.cancel_timer(),
                MountAction::Remount => {
                    this.resume.set(false);
                    this.mount();
                }
            }
        });
        this
    }

    pub fn status(&self) -> MountStatus {
        self.status.borrow().clone()
    }

    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    pub fn mountpoint(&self) -> Option<PathBuf> {
        match &*self.status.borrow() {
            MountStatus::Mounted(p) => Some(p.clone()),
            _ => None,
        }
    }

    fn set_status(&self, s: MountStatus) {
        *self.status.borrow_mut() = s;
        self.changed.notify();
    }

    fn schedule_unmount(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(UNMOUNT_DELAY, move || {
            let Some(this) = weak.upgrade() else { return };
            this.timer.borrow_mut().take();
            if this.ctx.state.with(|d| d.is_active()) {
                return;
            }
            if this.mount.borrow().is_some() {
                log::info!("fuse: tunnel dropped, releasing the mount");
                this.resume.set(true);
                this.unmount();
            }
        });
        *self.timer.borrow_mut() = Some(id);
    }

    fn cancel_timer(&self) {
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
    }

    /// Mounts the connected phone. Errors are reported through [`MountManager::error`].
    pub fn mount(self: &Rc<Self>) {
        if !matches!(*self.status.borrow(), MountStatus::Unmounted) {
            return;
        }
        let Some(client) = self.ctx.hub.client() else {
            *self.error.borrow_mut() = Some("Phone not connected".into());
            return self.changed.notify();
        };
        if !self.ctx.state.with(|d| d.is_active()) {
            *self.error.borrow_mut() = Some("Phone not connected".into());
            return self.changed.notify();
        }
        let name = self.ctx.state.with(|d| d.phone_name());
        let rt = self.ctx.hub.runtime();
        self.error.borrow_mut().take();
        self.set_status(MountStatus::Mounting);
        let weak = Rc::downgrade(self);
        let generation = self.ctx.hub.generation();
        self.ctx.hub.spawn_blocking(
            move || -> Result<PhoneMount, MountError> {
                let at = conduit_fuse::default_mountpoint(&name)?;
                PhoneMount::mount(client.vfs_backend(), rt, &at, &name)
            },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                match r {
                    Ok(m) => {
                        let at = m.mountpoint().to_path_buf();
                        *this.mount.borrow_mut() = Some(m);
                        log::info!("fuse: phone mounted");
                        this.set_status(MountStatus::Mounted(at));
                        // Another phone became the active one while this one was mounted.
                        if this.ctx.hub.generation() != generation {
                            return this.unmount();
                        }
                        // The tunnel may have dropped while mounting.
                        if !this.ctx.state.with(|d| d.is_active()) && this.timer.borrow().is_none() {
                            this.schedule_unmount();
                        }
                    }
                    Err(e) => {
                        log::warn!("fuse: mount failed");
                        *this.error.borrow_mut() = Some(e.to_string());
                        this.set_status(MountStatus::Unmounted);
                    }
                }
            },
        );
    }

    /// Unmounts (off the main thread). A busy mount is detached lazily by the FUSE layer.
    pub fn unmount(self: &Rc<Self>) {
        let Some(m) = self.mount.borrow_mut().take() else { return };
        self.set_status(MountStatus::Unmounting);
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn_blocking(
            move || m.unmount(),
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                if let Err(e) = r {
                    *this.error.borrow_mut() = Some(e.to_string());
                }
                this.set_status(MountStatus::Unmounted);
            },
        );
    }

    /// The user turned the mount off: don't bring it back with the next session.
    pub fn unmount_by_user(self: &Rc<Self>) {
        self.resume.set(false);
        self.cancel_timer();
        self.unmount();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_changes_drive_the_mount() {
        assert_eq!(on_session(false, true, false, false), MountAction::ScheduleUnmount);
        assert_eq!(on_session(false, true, true, false), MountAction::None);
        assert_eq!(on_session(true, true, true, false), MountAction::CancelUnmount);
        assert_eq!(on_session(true, false, false, true), MountAction::Remount);
        assert_eq!(on_session(true, false, false, false), MountAction::None);
        assert_eq!(on_session(false, false, false, true), MountAction::None);
    }
}
