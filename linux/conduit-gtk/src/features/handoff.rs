//! Screenshot and share handoff with the phone (ports of `ScreenshotHandoffController.swift` and
//! `HandoffController.swift`).
//!
//! * **Screenshots**: with "Screenshot popups" or "Auto-copy screenshots" on, the phone pushes
//!   each new screenshot (`subscribe_screenshots`, a <= 64 KiB JPEG preview). A popup shows the
//!   preview as a desktop notification with Copy / Save (an in-window toast without a daemon);
//!   auto-copy reads the full image (`vfs_read_file`, <= 16 MiB) onto the clipboard. Save writes
//!   it to `~/Downloads/Conduit` under a sanitized image name.
//! * **Phone shares** (`subscribe_shares`): links (http/https only) offer Open / Copy, text offers
//!   Copy, a pushed clipboard is copied at once, files are pulled into `~/Downloads/Conduit`
//!   (never overwriting; risky types are only shown in their folder) and then released.
//! * **Sending**: an http(s) link opens on the phone (`handoff_open_url`); a file is uploaded to
//!   `/Download/Conduit` (renamed on conflict) and offered to open (`handoff_open_file`).
//!
//! Every handoff is listed in a short in-memory activity list for the Alerts page.
//! Privacy: link, text and file names are shown to the user only; logs carry counts.

use crate::client::{error_text, HubEvent, SWITCHED};
use crate::features::clipboard::ClipboardSync;
use crate::features::policy::{self, IncomingShare, ShareKind};
use crate::features::transfers::{Batch, Feed, Receipt};
use crate::features::Observers;
use crate::state::Changes;
use crate::ui::Ctx;
use conduit_ffi::{
    ConduitError, ScreenshotInfo, ScreenshotListener, ScreenshotSubscription, ScreenshotUpdate, ShareListener,
    ShareSubscription, ShareUpdate,
};
use conduit_platform::notify::{Alert, Notifier, NotifierEvent};
use gtk::{gdk, gio, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Most entries kept in the activity list.
const MAX_ACTIVITY: usize = 100;

/// One handoff, newest first in [`Handoff::activity`].
#[derive(Clone)]
pub enum Activity {
    Screenshot(ScreenshotInfo),
    LinkIn(String),
    LinkOut(String),
    TextIn(String),
    ClipboardIn { chars: usize },
    /// Files that moved together, either way.
    Transfer(Box<Batch>),
}

#[derive(Clone)]
pub struct ActivityEntry {
    /// Never used twice in a session.
    pub id: u64,
    pub at_ms: i64,
    pub what: Activity,
}

enum Incoming {
    Screenshot(ScreenshotUpdate),
    Share(ShareUpdate),
}

/// Forwards both phone feeds into one channel drained on the main loop.
struct Forward(async_channel::Sender<(u64, Incoming)>, u64);

impl ScreenshotListener for Forward {
    fn on_screenshot(&self, update: ScreenshotUpdate) {
        let _ = self.0.try_send((self.1, Incoming::Screenshot(update)));
    }
}

impl ShareListener for Forward {
    fn on_share(&self, update: ShareUpdate) {
        let _ = self.0.try_send((self.1, Incoming::Share(update)));
    }
}

type ActionHandler = Rc<dyn Fn(&str)>;

pub struct Handoff {
    ctx: Ctx,
    clipboard: Rc<ClipboardSync>,
    subs: RefCell<Option<(Arc<ScreenshotSubscription>, Arc<ShareSubscription>)>>,
    /// Tagged with the hub's generation: what the previous phone sent last is dropped.
    tx: async_channel::Sender<(u64, Incoming)>,
    connected: Cell<bool>,
    /// The screenshot watch state last applied on the phone this session.
    applied: Cell<Option<bool>>,
    notifier: RefCell<Option<Arc<Notifier>>>,
    notifier_pending: Cell<bool>,
    handlers: RefCell<HashMap<u32, ActionHandler>>,
    activity: RefCell<VecDeque<ActivityEntry>>,
    next_activity: Cell<u64>,
    status: RefCell<Option<String>>,
    status_gen: Cell<u64>,
    sending: Cell<bool>,
    /// Received files are shown by the transfer panel, which has their progress already.
    on_files: RefCell<Option<Rc<dyn Fn(Receipt)>>>,
    /// A transfer in the list went on (four times a second): only Activity follows it.
    pub progress: Observers,
    pub changed: Observers,
}

/// Transfers reach the list through the transfer panel: files that move together are one entry.
impl Feed for Handoff {
    fn record(&self, b: Batch) -> u64 {
        Handoff::record(self, Activity::Transfer(Box::new(b)))
    }

    fn update(&self, id: u64, b: Batch) {
        if let Some(e) = self.activity.borrow_mut().iter_mut().find(|e| e.id == id) {
            e.what = Activity::Transfer(Box::new(b));
        }
        self.progress.notify();
    }
}

impl Handoff {
    pub fn start(ctx: &Ctx, clipboard: Rc<ClipboardSync>) -> Rc<Self> {
        let (tx, rx) = async_channel::unbounded();
        let this = Rc::new(Self {
            ctx: ctx.clone(),
            clipboard,
            subs: RefCell::new(None),
            tx,
            connected: Cell::new(false),
            applied: Cell::new(None),
            notifier: RefCell::new(None),
            notifier_pending: Cell::new(false),
            handlers: RefCell::new(HashMap::new()),
            activity: RefCell::new(VecDeque::new()),
            next_activity: Cell::new(1),
            status: RefCell::new(None),
            status_gen: Cell::new(0),
            sending: Cell::new(false),
            on_files: RefCell::new(None),
            progress: Observers::default(),
            changed: Observers::default(),
        });
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while let Ok((generation, msg)) = rx.recv().await {
                let Some(this) = weak.upgrade() else { return };
                if generation != this.ctx.hub.generation() {
                    continue;
                }
                match msg {
                    Incoming::Screenshot(u) => this.on_screenshot(u),
                    Incoming::Share(u) => this.on_share(u),
                }
            }
        });
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            let Some(this) = weak.upgrade() else { return };
            match ev {
                HubEvent::ClientChanged(alive) => this.attach(*alive),
                HubEvent::PhoneChanged => this.forget_phone(),
                _ => {}
            }
        });
        if ctx.hub.has_client() {
            this.attach(true);
        }
        let weak = Rc::downgrade(&this);
        ctx.state.listen(move |d, ch| {
            let Some(this) = weak.upgrade() else { return };
            if ch.contains(Changes::SESSION) {
                let active = d.is_active();
                if this.connected.replace(active) != active {
                    this.applied.set(None);
                    this.changed.notify();
                }
            }
            if ch.contains(Changes::SESSION | Changes::SETTINGS) {
                this.apply_screenshot_watch();
            }
            if ch.contains(Changes::CAPS) && d.caps.as_ref().is_some_and(|c| c.notification_daemon) {
                this.connect_notifier();
            }
        });
        this
    }

    /// A screenshot in the list is only a preview: Copy and Save read the file from the phone it
    /// was taken on. Everything else in the list is already on this computer.
    fn forget_phone(&self) {
        self.activity.borrow_mut().retain(|a| !matches!(a.what, Activity::Screenshot(_)));
        self.changed.notify();
    }

    fn attach(&self, alive: bool) {
        if let Some((s, h)) = self.subs.borrow_mut().take() {
            s.cancel();
            h.cancel();
        }
        self.applied.set(None);
        if !alive {
            return;
        }
        let Some(client) = self.ctx.hub.client() else { return };
        let l = Arc::new(Forward(self.tx.clone(), self.ctx.hub.generation()));
        let s = client.subscribe_screenshots(l.clone());
        let h = client.subscribe_shares(l);
        *self.subs.borrow_mut() = Some((s, h));
    }

    fn screenshots_wanted(&self) -> bool {
        let s = self.ctx.settings.borrow();
        s.screenshot_popups || s.auto_copy_screenshots
    }

    /// Turns the phone's screenshot watcher on or off to match the settings (once per change).
    fn apply_screenshot_watch(self: &Rc<Self>) {
        if !self.connected.get() {
            return;
        }
        let want = self.screenshots_wanted();
        if self.applied.get() == Some(want) {
            return;
        }
        self.applied.set(Some(want));
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move { c.set_screenshot_handoff(want).await },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                if let Err(e) = r {
                    this.applied.set(None);
                    log::info!("screenshot handoff not {}: {}", if want { "enabled" } else { "disabled" }, kind(&e));
                }
            },
        );
    }

    // -----------------------------------------------------------------------------------------
    // Desktop notifications (own connection; the shell's is reserved for phone alerts)
    // -----------------------------------------------------------------------------------------

    fn connect_notifier(self: &Rc<Self>) {
        if self.notifier.borrow().is_some() || self.notifier_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(
            async {
                match Notifier::connect().await {
                    Ok(n) if n.available() => Some(Arc::new(n)),
                    _ => None,
                }
            },
            move |n: Option<Arc<Notifier>>| {
                let Some(this) = weak.upgrade() else { return };
                this.notifier_pending.set(false);
                let Some(n) = n else { return };
                let mut rx = n.events();
                *this.notifier.borrow_mut() = Some(n);
                let weak = Rc::downgrade(&this);
                glib::spawn_future_local(async move {
                    loop {
                        match rx.recv().await {
                            Ok(ev) => {
                                let Some(this) = weak.upgrade() else { break };
                                this.on_notifier(ev);
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                });
            },
        );
    }

    fn on_notifier(&self, ev: NotifierEvent) {
        match ev {
            NotifierEvent::Action { id, key } => {
                if key == conduit_platform::notify::DEFAULT_ACTION {
                    self.ctx.app.activate();
                    return;
                }
                let h = self.handlers.borrow().get(&id).cloned();
                if let Some(h) = h {
                    h(&key);
                }
            }
            NotifierEvent::Closed { id } => {
                self.handlers.borrow_mut().remove(&id);
            }
            NotifierEvent::Reply { .. } => {}
        }
    }

    /// Shows a handoff notice: a desktop notification with `actions`, or an in-window toast with
    /// the first action as its button.
    fn notice(
        self: &Rc<Self>,
        title: &str,
        body: &str,
        icon_png: Option<Vec<u8>>,
        actions: Vec<(&'static str, &'static str)>,
        on_action: impl Fn(&str) + 'static,
    ) {
        let notifier = self.notifier.borrow().clone();
        let on_action: ActionHandler = Rc::new(on_action);
        match notifier {
            Some(n) => {
                let mut acts = vec![(conduit_platform::notify::DEFAULT_ACTION.to_owned(), "Open Conduit".to_owned())];
                acts.extend(actions.iter().map(|(k, l)| ((*k).to_owned(), (*l).to_owned())));
                let alert = Alert {
                    app_name: "Conduit".into(),
                    summary: title.to_owned(),
                    body: body.to_owned(),
                    icon_png,
                    actions: acts,
                    ..Default::default()
                };
                let weak = Rc::downgrade(self);
                self.ctx.hub.spawn(async move { n.show(&alert).await.ok() }, move |id: Option<u32>| {
                    if let (Some(this), Some(id)) = (weak.upgrade(), id) {
                        this.handlers.borrow_mut().insert(id, on_action);
                    }
                });
            }
            None => {
                let text = if body.is_empty() { title.to_owned() } else { format!("{title}: {body}") };
                let toast = adw::Toast::new(&crate::toasts::first_line(&text, 100));
                toast.set_use_markup(false);
                toast.set_timeout(8);
                if let Some((key, label)) = actions.first().copied() {
                    toast.set_button_label(Some(label));
                    toast.connect_button_clicked(move |_| on_action(key));
                }
                match self.ctx.window().and_then(|w| find_overlay(w.upcast_ref())) {
                    Some(o) => o.add_toast(toast),
                    None => self.ctx.toast(&text),
                }
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Activity and status
    // -----------------------------------------------------------------------------------------

    fn record(&self, what: Activity) -> u64 {
        let mut a = self.activity.borrow_mut();
        let id = self.next_activity.get();
        self.next_activity.set(id + 1);
        a.push_front(ActivityEntry { id, at_ms: policy::now_ms(), what });
        a.truncate(MAX_ACTIVITY);
        drop(a);
        self.changed.notify();
        id
    }

    pub fn set_on_files(&self, f: impl Fn(Receipt) + 'static) {
        self.on_files.replace(Some(Rc::new(f)));
    }

    pub fn notifier(&self) -> Option<Arc<Notifier>> {
        self.notifier.borrow().clone()
    }

    /// Recent handoffs, newest first.
    pub fn activity(&self) -> Vec<ActivityEntry> {
        self.activity.borrow().iter().cloned().collect()
    }

    pub fn clear_activity(&self) {
        self.activity.borrow_mut().clear();
        self.changed.notify();
    }

    pub fn status(&self) -> Option<String> {
        self.status.borrow().clone()
    }

    /// Copies a text share again from the activity list.
    pub fn copy_text_from_activity(self: &Rc<Self>, text: &str) {
        self.clipboard.copy_text(text);
        self.set_status("Text copied");
    }

    pub fn is_sending(&self) -> bool {
        self.sending.get()
    }

    pub fn is_connected(&self) -> bool {
        self.connected.get()
    }

    /// Sets the status line; it clears itself after 8 s unless replaced.
    fn set_status(self: &Rc<Self>, s: impl Into<String>) {
        *self.status.borrow_mut() = Some(s.into());
        let gen = self.status_gen.get() + 1;
        self.status_gen.set(gen);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_secs(8), move || {
            if let Some(this) = weak.upgrade() {
                if this.status_gen.get() == gen {
                    this.status.borrow_mut().take();
                    this.changed.notify();
                }
            }
        });
        self.changed.notify();
    }

    // -----------------------------------------------------------------------------------------
    // Screenshots
    // -----------------------------------------------------------------------------------------

    fn on_screenshot(self: &Rc<Self>, u: ScreenshotUpdate) {
        let ScreenshotUpdate::Screenshot { screenshot } = u else { return };
        let (popups, auto_copy) = {
            let s = self.ctx.settings.borrow();
            (s.screenshot_popups, s.auto_copy_screenshots)
        };
        if !popups && !auto_copy {
            return;
        }
        self.record(Activity::Screenshot(screenshot.clone()));
        if auto_copy {
            self.copy_screenshot(&screenshot);
        }
        if popups {
            let icon = png_from_preview(&screenshot.preview_jpeg);
            let body = format!(
                "{}×{} · {}{}",
                screenshot.width,
                screenshot.height,
                policy::format_bytes(screenshot.size_bytes),
                if auto_copy { " · copied" } else { "" }
            );
            let (weak, phone) = (Rc::downgrade(self), self.ctx.hub.for_this_phone());
            let shot = screenshot.clone();
            let actions = if auto_copy { vec![("save", "Save")] } else { vec![("copy", "Copy"), ("save", "Save")] };
            self.notice("Screenshot from phone", &body, icon, actions, move |key| {
                let Some(this) = weak.upgrade() else { return };
                if !phone.is_current() {
                    return this.ctx.toast(SWITCHED);
                }
                match key {
                    "copy" => this.copy_screenshot(&shot),
                    "save" => this.save_screenshot(&shot),
                    _ => {}
                }
            });
        }
    }

    /// Reads the full screenshot and puts it on the clipboard (never sent back to the phone).
    pub fn copy_screenshot(self: &Rc<Self>, s: &ScreenshotInfo) {
        if s.size_bytes > u64::from(policy::MAX_SCREENSHOT_BYTES) {
            return self.set_status("The screenshot is too large to copy");
        }
        let path = s.vfs_path.clone();
        let mime = s.mime.clone();
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move { c.vfs_read_file(path, policy::MAX_SCREENSHOT_BYTES).await },
            move |r: Result<Vec<u8>, ConduitError>| {
                let Some(this) = weak.upgrade() else { return };
                match r {
                    Ok(bytes) => {
                        this.clipboard.copy_image(&mime, bytes);
                        this.set_status("Screenshot copied");
                    }
                    Err(e) => this.set_status(format!("Couldn't copy the screenshot: {}", error_text(&e))),
                }
            },
        );
    }

    /// Downloads the full screenshot into `~/Downloads/Conduit`.
    pub fn save_screenshot(self: &Rc<Self>, s: &ScreenshotInfo) {
        let name = policy::screenshot_name(&s.name, &s.mime);
        let remote = s.vfs_path.clone();
        let root = downloads_root();
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move {
                let dest = prepare_destination(&root?, &name).await?;
                c.vfs_download_file(remote, dest.to_string_lossy().into_owned()).await?;
                Ok(dest)
            },
            move |r: Result<PathBuf, ConduitError>| {
                let Some(this) = weak.upgrade() else { return };
                match r {
                    Ok(dest) => {
                        this.set_status("Screenshot saved to Downloads/Conduit");
                        this.notice_saved(Receipt { files: vec![dest], total: 1, failure: None, can_open: true });
                    }
                    Err(e) => this.set_status(format!("Couldn't save the screenshot: {}", error_text(&e))),
                }
            },
        );
    }

    // -----------------------------------------------------------------------------------------
    // Phone shares
    // -----------------------------------------------------------------------------------------

    fn on_share(self: &Rc<Self>, u: ShareUpdate) {
        match u {
            ShareUpdate::Url { url, .. } => {
                let Some(p) = policy::present_share(&IncomingShare::Url(&url)) else { return };
                let ShareKind::Link { url } = p.kind else { return };
                self.record(Activity::LinkIn(url.clone()));
                let weak = Rc::downgrade(self);
                self.notice(&p.title, &p.detail, None, vec![("open", "Open"), ("copy", "Copy")], move |key| {
                    let Some(this) = weak.upgrade() else { return };
                    match key {
                        "open" => this.open_url(&url),
                        "copy" => {
                            this.clipboard.copy_text(&url);
                            this.set_status("Link copied");
                        }
                        _ => {}
                    }
                });
            }
            ShareUpdate::Text { text, .. } => {
                let Some(p) = policy::present_share(&IncomingShare::Text(&text)) else { return };
                self.record(Activity::TextIn(text.clone()));
                let weak = Rc::downgrade(self);
                self.notice(&p.title, &p.detail, None, vec![("copy", "Copy")], move |key| {
                    if let (Some(this), "copy") = (weak.upgrade(), key) {
                        this.clipboard.copy_text(&text);
                        this.set_status("Text copied");
                    }
                });
            }
            ShareUpdate::Clipboard { text, .. } => {
                let Some(p) = policy::present_share(&IncomingShare::Clipboard(&text)) else { return };
                self.clipboard.copy_text(&text);
                self.record(Activity::ClipboardIn { chars: text.chars().count() });
                self.notice(&p.title, &p.detail, None, Vec::new(), |_| {});
            }
            ShareUpdate::Files { share_id, files } => {
                let list: Vec<(&str, u64)> = files.iter().map(|f| (f.name.as_str(), f.size_bytes)).collect();
                let Some(p) = policy::present_share(&IncomingShare::Files(list)) else {
                    self.release_share(share_id);
                    return;
                };
                let ShareKind::Files { names, can_open } = p.kind else { return };
                let sizes: Vec<u64> = files.iter().map(|f| f.size_bytes).collect();
                self.receive_files(share_id, names, sizes, can_open);
            }
            ShareUpdate::Offline => {}
        }
    }

    fn release_share(&self, share_id: u64) {
        self.ctx.hub.call_quiet(move |c| async move { c.handoff_release_shared(share_id).await }, |_| {});
    }

    fn receive_files(self: &Rc<Self>, share_id: u64, names: Vec<String>, sizes: Vec<u64>, can_open: bool) {
        let total = names.len();
        let root = downloads_root();
        self.set_status(format!("Receiving {total} file{} from the phone…", if total == 1 { "" } else { "s" }));
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move {
                let root = match root {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = c.handoff_release_shared(share_id).await;
                        return Ok((Vec::new(), Some(error_text(&e))));
                    }
                };
                let mut saved = Vec::new();
                let mut failure = None;
                for (i, (name, size)) in names.iter().zip(sizes).enumerate() {
                    let dest = match prepare_destination(&root, name).await {
                        Ok(d) => d,
                        Err(e) => {
                            failure = Some(error_text(&e));
                            break;
                        }
                    };
                    let index = u16::try_from(i).unwrap_or(u16::MAX);
                    match c.handoff_download_shared(share_id, index, dest.to_string_lossy().into_owned(), size).await {
                        Ok(_) => saved.push(dest),
                        Err(e) => {
                            failure = Some(error_text(&e));
                            break;
                        }
                    }
                }
                let _ = c.handoff_release_shared(share_id).await;
                Ok::<_, ConduitError>((saved, failure))
            },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                let (saved, failure) = match r {
                    Ok(v) => v,
                    Err(e) => (Vec::new(), Some(error_text(&e))),
                };
                log::info!("handoff: received {}/{} shared files", saved.len(), total);
                match &failure {
                    Some(f) if saved.is_empty() => this.set_status(format!("Files not received: {f}")),
                    Some(f) => this.set_status(format!("Received {} of {total} files: {f}", saved.len())),
                    None => this.set_status(format!("Saved {} file{} to Downloads/Conduit", saved.len(), if saved.len() == 1 { "" } else { "s" })),
                }
                let on_files = this.on_files.borrow().clone();
                if let Some(f) = on_files {
                    f(Receipt { files: saved, total, failure, can_open });
                }
            },
        );
    }

    /// How a share ended, as a desktop notification with Open / Show in folder / Copy.
    pub fn notice_saved(self: &Rc<Self>, r: Receipt) {
        let mut actions = Vec::new();
        if !r.failed() {
            if r.can_open {
                actions.push(("open", "Open"));
            }
            actions.extend([("show", "Show in folder"), ("copy", "Copy")]);
        }
        let weak = Rc::downgrade(self);
        self.notice(r.title(), &r.detail(), None, actions, move |key| {
            let Some(this) = weak.upgrade() else { return };
            let Some(act) = ReceiptAction::of(key) else { return };
            let ctx = this.ctx.clone();
            this.act_on_receipt(&r, act, move |there| {
                if !there {
                    ctx.toast("Moved or deleted");
                }
            });
        });
    }

    /// Does `act` with those received files that are still where they were saved; `done(false)` once all are gone.
    pub fn act_on_receipt(self: &Rc<Self>, r: &Receipt, act: ReceiptAction, done: impl FnOnce(bool) + 'static) {
        let files = r.files.clone();
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn_blocking(
            move || files.into_iter().filter(|p| p.exists()).collect::<Vec<_>>(),
            move |files: Vec<PathBuf>| {
                let Some(this) = weak.upgrade() else { return };
                match act {
                    ReceiptAction::Open => files.iter().for_each(|p| this.open_local(p, false)),
                    ReceiptAction::Show => files.iter().take(1).for_each(|p| this.open_local(p, true)),
                    ReceiptAction::Copy if files.is_empty() => {}
                    ReceiptAction::Copy => this.clipboard.copy_files(&files),
                }
                done(!files.is_empty());
            },
        );
    }

    /// Opens a downloaded file (never a risky type) or shows it in its folder.
    pub fn open_local(&self, path: &Path, reveal: bool) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let reveal = reveal || policy::is_risky_to_open(&name);
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(path)));
        let window = self.ctx.window();
        let ctx = self.ctx.clone();
        let done = move |r: Result<(), glib::Error>| {
            if r.is_err() {
                ctx.toast("Couldn't open it on this computer");
            }
        };
        if reveal {
            launcher.open_containing_folder(window.as_ref(), None::<&gio::Cancellable>, done);
        } else {
            launcher.launch(window.as_ref(), None::<&gio::Cancellable>, done);
        }
    }

    /// Opens a validated http(s) link in the desktop browser.
    pub fn open_url(&self, url: &str) {
        let Some(url) = policy::validated_url(url) else { return };
        let window = self.ctx.window();
        let ctx = self.ctx.clone();
        gtk::UriLauncher::new(&url).launch(window.as_ref(), None::<&gio::Cancellable>, move |r| {
            if r.is_err() {
                ctx.toast("Couldn't open the link");
            }
        });
    }

    // -----------------------------------------------------------------------------------------
    // Sending to the phone
    // -----------------------------------------------------------------------------------------

    /// Opens an http(s) link on the phone. `false` when the link was refused before sending.
    pub fn send_url(self: &Rc<Self>, raw: &str) -> bool {
        let Some(url) = policy::validated_url(raw) else {
            self.set_status("Only http and https links can be sent to the phone");
            return false;
        };
        if !self.connected.get() {
            self.set_status("Connect your phone first");
            return false;
        }
        self.sending.set(true);
        self.set_status("Sending link…");
        let weak = Rc::downgrade(self);
        let sent = url.clone();
        self.ctx.hub.call(
            move |c| async move { c.handoff_open_url(url).await },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                this.sending.set(false);
                match r {
                    Ok(()) => {
                        this.record(Activity::LinkOut(sent));
                        this.set_status("Link sent. Tap the notification on your phone to open it");
                    }
                    Err(e) => this.set_status(format!("Link not sent: {}", error_text(&e))),
                }
            },
        );
        true
    }

    /// Uploads local files one after another to `/Download/Conduit` and offers the last to open.
    pub fn send_files(self: &Rc<Self>, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if !self.connected.get() {
            return self.set_status("Connect your phone first");
        }
        self.sending.set(true);
        let n = paths.len();
        self.set_status(if n == 1 { "Sending file…".to_owned() } else { format!("Sending {n} files…") });
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move {
                let mut sent: Vec<String> = Vec::new();
                let mut failure: Option<String> = None;
                let _ = c.vfs_mkdir("/Download".into()).await;
                let _ = c.vfs_mkdir(policy::PHONE_INBOX.into()).await;
                for p in paths {
                    match send_one(&c, &p).await {
                        Ok(remote) => sent.push(remote),
                        Err(e) => {
                            failure = Some(e);
                            break;
                        }
                    }
                }
                let mut opened = true;
                if let [remote] = sent.as_slice() {
                    opened = c.handoff_open_file(remote.clone()).await.is_ok();
                }
                Ok::<_, ConduitError>((sent, failure, opened))
            },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                this.sending.set(false);
                let (sent, failure, opened) = match r {
                    Ok(v) => v,
                    Err(e) => (Vec::new(), Some(error_text(&e)), false),
                };
                let msg = match (failure, sent.len()) {
                    (Some(f), 0) => format!("Not sent: {f}"),
                    (Some(f), k) => format!("Sent {k} of {n}: {f}"),
                    (None, 1) if opened => "Sent. Tap the notification on your phone to open it".to_owned(),
                    (None, 1) => "Saved to Download/Conduit on the phone".to_owned(),
                    (None, k) => format!("Sent {k} files to Download/Conduit on the phone"),
                };
                this.set_status(msg);
            },
        );
    }
}

/// What can be done with received files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptAction {
    Open,
    Show,
    Copy,
}

impl ReceiptAction {
    fn of(key: &str) -> Option<ReceiptAction> {
        match key {
            "open" => Some(ReceiptAction::Open),
            "show" => Some(ReceiptAction::Show),
            "copy" => Some(ReceiptAction::Copy),
            _ => None,
        }
    }
}

fn display_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".to_owned())
}

/// Uploads one regular file to `/Download/Conduit`, retrying with a tagged name on conflict.
async fn send_one(c: &conduit_ffi::ConduitClient, path: &Path) -> Result<String, String> {
    let meta = tokio::fs::metadata(path).await.map_err(|_| "file not readable".to_owned())?;
    if !meta.is_file() {
        return Err("only files can be sent, not folders".to_owned());
    }
    if meta.len() > policy::MAX_FILE_BYTES {
        return Err("the file is larger than 4 GB".to_owned());
    }
    let local = path.to_string_lossy().into_owned();
    let base = policy::sanitize_name(&display_name(path), "File");
    let mut candidate = base.clone();
    for attempt in 0..4u32 {
        let remote = policy::join_path(policy::PHONE_INBOX, &candidate);
        match c.vfs_upload_file(local.clone(), remote.clone(), false).await {
            Ok(_) => return Ok(remote),
            Err(ConduitError::Conflict) if attempt < 3 => {
                let tag = (policy::now_ms() as u32 ^ std::process::id().rotate_left(attempt)) & 0xFFFF;
                candidate = policy::tagged_name(&base, tag);
            }
            Err(e) => return Err(error_text(&e)),
        }
    }
    Err("a file with that name already exists".to_owned())
}

/// `Downloads/Conduit`, or an error to show when there is no home folder to put it in.
fn downloads_root() -> Result<PathBuf, ConduitError> {
    conduit_platform::paths::downloads_dir()
        .map_err(|_| ConduitError::FileSystem { message: "HOME is not set, so there is no Downloads folder".into() })
}

/// Creates `root` (normal permissions: it is the user's Downloads) and picks a free name in it.
async fn prepare_destination(root: &Path, name: &str) -> Result<PathBuf, ConduitError> {
    tokio::fs::create_dir_all(root)
        .await
        .map_err(|_| ConduitError::FileSystem { message: "Downloads/Conduit can't be created".into() })?;
    policy::unique_destination(root, name, |p| p.exists())
        .ok_or_else(|| ConduitError::FileSystem { message: "no free file name in Downloads/Conduit".into() })
}

/// The JPEG preview as PNG bytes for the notification icon (GDK decodes it; in memory only).
fn png_from_preview(jpeg: &[u8]) -> Option<Vec<u8>> {
    if jpeg.is_empty() {
        return None;
    }
    let tex = gdk::Texture::from_bytes(&glib::Bytes::from(jpeg)).ok()?;
    Some(tex.save_to_png_bytes().to_vec())
}

/// The window's toast overlay (depth-first), for toasts with a button.
pub fn find_overlay(w: &gtk::Widget) -> Option<adw::ToastOverlay> {
    if let Ok(o) = w.clone().downcast::<adw::ToastOverlay>() {
        return Some(o);
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(o) = find_overlay(&c) {
            return Some(o);
        }
        child = c.next_sibling();
    }
    None
}

fn kind(e: &ConduitError) -> &'static str {
    match e {
        ConduitError::NotConnected => "not connected",
        ConduitError::Timeout => "timeout",
        ConduitError::Remote { .. } => "remote error",
        _ => "error",
    }
}
