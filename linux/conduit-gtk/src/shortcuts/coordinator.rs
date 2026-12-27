//! Runs every keyboard shortcut from the store (port of `ShortcutCoordinator.swift`):
//!
//! - App Navigation and Actions & Toggles are application accelerators
//!   (`set_accels_for_action("app.shortcut('<id>')", …)`), live in every Conduit window and kept
//!   in step with the store on every change.
//! - Mirror Mode and PC Mode go to the GlobalShortcuts portal for the **active scope only**
//!   ([`ShortcutCoordinator::set_active_scope`]). The live one is also an in-app accelerator while
//!   the portal has not bound it (the phone's screen and the PC Mode taskbar can be Conduit
//!   windows).
//! - Everything pauses while the Settings editor records a shortcut.
//!
//! Features register what an action does with [`ShortcutCoordinator::on_action`]; navigation,
//! Open Settings and Show / Hide Window are built in. An action nobody handles says so in a toast.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use adw::prelude::*;
use gtk::{gio, glib};

use super::catalog::{ShortcutAction, ShortcutScope};
use super::model::KeyCombo;
use super::portal::{PortalClient, PortalEvent, PortalShortcut, PortalStatus};
use super::store::{Assignment, ShortcutStore};
use crate::ui::{Ctx, Section};

/// The application action every in-app shortcut activates, with the action id as target.
pub const GACTION: &str = "shortcut";

type Handler = Rc<dyn Fn()>;
type Listener = Rc<dyn Fn()>;
/// What [`ShortcutCoordinator::subscribe`] gave.
pub type ListenerId = u64;

pub struct ShortcutCoordinator {
    ctx: Ctx,
    /// `None` when there is no home folder: overrides then live only for this run.
    path: Option<PathBuf>,
    store: RefCell<ShortcutStore>,
    handlers: RefCell<HashMap<ShortcutAction, Handler>>,
    scope: Cell<Option<ShortcutScope>>,
    recording: Cell<bool>,
    /// The mirrored phone gets every key: the app's own are off.
    keys_to_phone: Cell<bool>,
    portal: RefCell<Option<PortalClient>>,
    portal_status: RefCell<PortalStatus>,
    /// Action id -> the compositor's trigger description, from the last bind.
    portal_triggers: RefCell<BTreeMap<String, Option<String>>>,
    /// The set last sent to the portal (avoids rebinding, and re-prompting, for nothing).
    last_global: RefCell<Option<Vec<PortalShortcut>>>,
    listeners: RefCell<Vec<(ListenerId, Listener)>>,
    next_listener: Cell<ListenerId>,
    save_gen: Arc<AtomicU64>,
}

impl ShortcutCoordinator {
    /// Registers `app.shortcut`, applies the default accelerators, loads the user's overrides off
    /// the main thread and starts the portal worker. Call once from `app.rs` after the window
    /// exists (the window is only needed for Show / Hide Window).
    pub fn install(ctx: &Ctx) -> Rc<ShortcutCoordinator> {
        let path = conduit_platform::paths::config_dir().ok().map(|d| ShortcutStore::default_path(&d));
        let coord = Rc::new(ShortcutCoordinator {
            ctx: ctx.clone(),
            path: path.clone(),
            store: RefCell::new(ShortcutStore::new()),
            handlers: RefCell::new(HashMap::new()),
            scope: Cell::new(None),
            recording: Cell::new(false),
            keys_to_phone: Cell::new(false),
            portal: RefCell::new(None),
            portal_status: RefCell::new(PortalStatus::Probing),
            portal_triggers: RefCell::new(BTreeMap::new()),
            last_global: RefCell::new(None),
            listeners: RefCell::new(Vec::new()),
            next_listener: Cell::new(0),
            save_gen: Arc::new(AtomicU64::new(0)),
        });

        let weak = Rc::downgrade(&coord);
        let action = gio::SimpleAction::new(GACTION, Some(glib::VariantTy::STRING));
        action.connect_activate(move |_, param| {
            let Some(id) = param.and_then(|p| p.get::<String>()) else { return };
            if let (Some(c), Some(a)) = (weak.upgrade(), ShortcutAction::from_id(&id)) {
                c.perform(a);
            }
        });
        ctx.app.add_action(&action);
        coord.apply_accels();

        // Overrides: a small file, still read off the main thread.
        let weak = Rc::downgrade(&coord);
        ctx.hub.spawn_blocking(
            move || path.as_deref().map(ShortcutStore::load).unwrap_or_default(),
            move |loaded: ShortcutStore| {
                if let Some(c) = weak.upgrade() {
                    // Edits made before the load finished win over the file.
                    if !c.store.borrow().has_customizations() {
                        *c.store.borrow_mut() = loaded;
                    }
                    c.changed(false);
                }
            },
        );

        let app_id = ctx.app.application_id().map(|s| s.to_string());
        let (client, events) = PortalClient::start(&ctx.hub.runtime(), app_id);
        *coord.portal.borrow_mut() = Some(client);
        let weak: Weak<ShortcutCoordinator> = Rc::downgrade(&coord);
        glib::spawn_future_local(async move {
            while let Ok(ev) = events.recv().await {
                let Some(c) = weak.upgrade() else { break };
                c.on_portal_event(ev);
            }
        });
        coord
    }

    /// Stops the portal worker (closing its session). App shutdown.
    pub fn shutdown(&self) {
        if let Some(p) = self.portal.borrow_mut().take() {
            p.shutdown();
        }
    }

    // ---- Wiring for features ----

    /// What `action` does. Replaces an earlier handler (and any built-in one).
    pub fn on_action(&self, action: ShortcutAction, f: impl Fn() + 'static) {
        self.handlers.borrow_mut().insert(action, Rc::new(f));
    }

    /// Which system-wide scope is live: `Some(PcMode)` while PC Mode runs, `Some(MirrorMode)`
    /// while the Mirror session runs, `None` otherwise. App scopes are always live in-app.
    pub fn set_active_scope(&self, scope: Option<ShortcutScope>) {
        let scope = scope.filter(|s| s.uses_global_hotkeys());
        if self.scope.get() == scope {
            return;
        }
        self.scope.set(scope);
        self.apply_accels();
        self.apply_global();
    }

    pub fn active_scope(&self) -> Option<ShortcutScope> {
        self.scope.get()
    }

    /// Called back after every binding, portal or recording change (the editor, PC taskbar notes).
    pub fn subscribe(&self, f: impl Fn() + 'static) -> ListenerId {
        let id = self.next_listener.get();
        self.next_listener.set(id + 1);
        self.listeners.borrow_mut().push((id, Rc::new(f)));
        id
    }

    pub fn unsubscribe(&self, id: ListenerId) {
        self.listeners.borrow_mut().retain(|(other, _)| *other != id);
    }

    pub fn combo(&self, action: ShortcutAction) -> Option<KeyCombo> {
        self.store.borrow().combo(action)
    }

    pub fn store(&self) -> std::cell::Ref<'_, ShortcutStore> {
        self.store.borrow()
    }

    /// The GTK application id (`io.conduit.Conduit`), also the portal app id on Hyprland.
    pub fn app_id(&self) -> Option<String> {
        self.ctx.app.application_id().map(|s| s.to_string())
    }

    /// A short in-window message (never phone content).
    pub fn toast(&self, text: &str) {
        self.ctx.toast(text);
    }

    pub fn portal_status(&self) -> PortalStatus {
        self.portal_status.borrow().clone()
    }

    /// The compositor's description of the keys bound for `action`, when it is registered now.
    pub fn portal_trigger(&self, action: ShortcutAction) -> Option<String> {
        self.portal_triggers.borrow().get(action.id()).cloned().flatten()
    }

    // ---- Editing (the Settings editor) ----

    pub fn assign(&self, combo: KeyCombo, action: ShortcutAction) -> Assignment {
        let r = self.store.borrow_mut().assign(combo, action);
        if r == Assignment::Saved {
            self.changed(true);
        }
        r
    }

    pub fn reassign(&self, combo: KeyCombo, action: ShortcutAction) -> Assignment {
        let r = self.store.borrow_mut().reassign(combo, action);
        if r == Assignment::Saved {
            self.changed(true);
        }
        r
    }

    pub fn unassign(&self, action: ShortcutAction) {
        if self.store.borrow_mut().unassign(action) {
            self.changed(true);
        }
    }

    pub fn reset(&self, action: ShortcutAction) {
        if self.store.borrow_mut().reset(action) {
            self.changed(true);
        }
    }

    pub fn reset_all(&self) {
        if self.store.borrow_mut().reset_all() {
            self.changed(true);
        }
    }

    /// Pauses every shortcut while the editor records one (keys must reach the recorder).
    pub fn set_recording(&self, on: bool) {
        if self.recording.replace(on) != on {
            self.apply_accels();
        }
    }

    /// While the phone gets every key, those that work in all of Conduit's windows are the phone's, too.
    pub fn set_keys_to_phone(&self, on: bool) {
        if self.keys_to_phone.replace(on) != on {
            self.apply_accels();
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording.get()
    }

    // ---- Performing ----

    pub fn perform(&self, action: ShortcutAction) {
        if self.recording.get() {
            return;
        }
        let handler = self.handlers.borrow().get(&action).cloned();
        if let Some(f) = handler {
            f();
            return;
        }
        if let Some(s) = builtin_section(action) {
            if let Some(w) = self.ctx.window() {
                w.present();
            }
            self.ctx.navigate(s);
            return;
        }
        match action {
            ShortcutAction::ToggleWindow => match self.ctx.window() {
                // Close goes through the window's close handler (hide to tray, or quit).
                Some(w) if w.is_visible() && w.is_active() => w.close(),
                Some(w) => w.present(),
                None => self.ctx.app.activate(),
            },
            ShortcutAction::ToggleMirror if self.ctx.app.lookup_action("mirror-toggle").is_some() => {
                self.ctx.app.activate_action("mirror-toggle", None);
            }
            _ => self.ctx.toast(&format!("{} is not available yet", action.title())),
        }
    }

    // ---- Internals ----

    fn changed(&self, persist: bool) {
        self.apply_accels();
        self.apply_global();
        if persist {
            self.save();
        }
        self.notify();
    }

    fn notify(&self) {
        let listeners: Vec<Listener> = self.listeners.borrow().iter().map(|(_, f)| Rc::clone(f)).collect();
        for f in listeners {
            f();
        }
    }

    /// Saves off the main thread; a slow older write never replaces a newer one.
    fn save(&self) {
        let snapshot = self.store.borrow().clone();
        let path = self.path.clone();
        let gen = self.save_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let latest = Arc::clone(&self.save_gen);
        let toasts = Rc::clone(&self.ctx.toasts);
        self.ctx.hub.spawn_blocking(
            move || {
                static WRITE: Mutex<()> = Mutex::new(());
                let _guard = WRITE.lock().unwrap_or_else(|p| p.into_inner());
                if latest.load(Ordering::SeqCst) != gen {
                    return Ok(());
                }
                snapshot.save(path.as_deref().ok_or_else(conduit_platform::paths::no_home)?)
            },
            move |r: std::io::Result<()>| {
                if let Err(e) = r {
                    log::warn!("shortcuts not saved: {:?}", e.kind());
                    toasts.info("Keyboard shortcuts could not be saved");
                }
            },
        );
    }

    fn in_app(&self, scope: ShortcutScope) -> bool {
        (scope.always_in_app() && !self.keys_to_phone.get())
            || (self.scope.get() == Some(scope)
                && !matches!(*self.portal_status.borrow(), PortalStatus::Bound { .. }))
    }

    fn apply_accels(&self) {
        let store = self.store.borrow();
        let recording = self.recording.get();
        for action in ShortcutAction::ALL {
            let detailed = detailed_action(action);
            let accel = store.combo(action).filter(|_| !recording && self.in_app(action.scope())).map(KeyCombo::to_accel);
            match accel {
                Some(a) => self.ctx.app.set_accels_for_action(&detailed, &[a.as_str()]),
                None => self.ctx.app.set_accels_for_action(&detailed, &[]),
            }
        }
    }

    /// Sends the active global scope's assigned shortcuts to the portal (or releases them).
    fn apply_global(&self) {
        if !self.portal_status.borrow().is_usable() {
            return;
        }
        let list: Vec<PortalShortcut> = match self.scope.get() {
            Some(scope) => self
                .store
                .borrow()
                .bindings_in(scope)
                .into_iter()
                .map(|(action, combo)| PortalShortcut {
                    id: action.id().to_owned(),
                    description: format!("{}: {}", scope.title(), action.title()),
                    preferred_trigger: Some(combo.to_portal_trigger()),
                })
                .collect(),
            None => Vec::new(),
        };
        if self.last_global.borrow().as_ref() == Some(&list) {
            return;
        }
        if list.is_empty() {
            self.portal_triggers.borrow_mut().clear();
        }
        if let Some(p) = self.portal.borrow().as_ref() {
            p.bind(list.clone());
        }
        *self.last_global.borrow_mut() = Some(list);
    }

    fn on_portal_event(&self, ev: PortalEvent) {
        match ev {
            PortalEvent::Activated(id) => {
                let Some(action) = ShortcutAction::from_id(&id) else { return };
                // Late events from a scope that just ended are dropped.
                if Some(action.scope()) == self.scope.get() {
                    self.perform(action);
                }
            }
            PortalEvent::Bound(list) => {
                *self.portal_triggers.borrow_mut() =
                    list.into_iter().map(|b| (b.id, b.trigger_description)).collect();
                self.notify();
            }
            PortalEvent::Status(status) => {
                // Bind requests sent while probing wait in the worker's queue; an unavailable
                // portal drops them, so nothing needs resending here.
                *self.portal_status.borrow_mut() = status;
                // The in-app fallback of the live scope depends on whether the portal bound it.
                self.apply_accels();
                self.notify();
            }
        }
    }
}

/// The section a built-in navigation shortcut opens.
pub fn builtin_section(action: ShortcutAction) -> Option<Section> {
    Some(match action {
        ShortcutAction::ShowHome => Section::Home,
        ShortcutAction::ShowFiles => Section::Files,
        ShortcutAction::ShowApps => Section::Apps,
        ShortcutAction::ShowAlerts => Section::Alerts,
        ShortcutAction::ShowMirror => Section::Mirror,
        ShortcutAction::ShowActivity => Section::Activity,
        ShortcutAction::ShowSettings | ShortcutAction::OpenSettings => Section::Settings,
        _ => return None,
    })
}

/// Actions [`ShortcutCoordinator::perform`] runs itself when no feature registered a handler.
pub fn is_builtin(action: ShortcutAction) -> bool {
    builtin_section(action).is_some() || action == ShortcutAction::ToggleWindow
}

/// `app.shortcut('mirror.back')`.
pub fn detailed_action(action: ShortcutAction) -> String {
    format!("app.{GACTION}('{}')", action.id())
}
