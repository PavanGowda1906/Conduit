//! Screenshot and share handoff with the phone (ports of `ScreenshotHandoffController.swift` and
//! `HandoffController.swift`).
//!
//! * **Screenshots**: with "Screenshot popups" or "Auto-copy photos and screenshots" on, the phone pushes
//!   each new screenshot (`subscribe_screenshots`, a <= 64 KiB JPEG preview). It is shown as a card
//!   in Conduit's window while that is in front (`ui/screenshot_card.rs`), else as a desktop
//!   notification with Copy / Save to Desktop (an in-window toast without a daemon); auto-copy
//!   reads the full image (`vfs_read_file`, <= 16 MiB) onto the clipboard. Save to Desktop writes
//!   it to the XDG desktop folder under a sanitized image name.
//! * **Phone shares** (`subscribe_shares`): links (http/https only) offer Open / Copy, text offers
//!   Copy, a pushed clipboard is copied at once, files are pulled into `~/Downloads/Conduit`
//!   (never overwriting; risky types are only shown in their folder) and then released.
//! * **Sending**: an http(s) link opens on the phone (`handoff_open_url`); a file is uploaded to
//!   `/Download/Conduit` (renamed on conflict) and offered to open (`handoff_open_file`).
//!
//! Every handoff is listed in a short in-memory activity list for the Alerts page.
//! Privacy: link, text and file names are shown to the user only; logs carry counts.

use crate::client::{error_text, ForPhone, HubEvent, SWITCHED};
use crate::features::clipboard::ClipboardSync;
use crate::features::patience::{had_arrived, Cause, Fault, Patience};
use crate::features::policy::{self, IncomingShare, ShareKind};
use crate::features::transfers::{Batch, Feed, Receipt};
use crate::features::Observers;
use crate::state::Changes;
use crate::ui::Ctx;
use conduit_ffi::{
    ConduitError, ScreenshotInfo, ScreenshotListener, ScreenshotSubscription, ScreenshotUpdate, ShareListener,
    ShareSubscription, ShareUpdate, TransferDirection, TransferItem,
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
    /// And how its last Copy or Save ended.
    Screenshot(ScreenshotInfo, Option<&'static str>),
    LinkIn(String),
    LinkOut(String),
    TextIn(String),
    ClipboardIn { chars: usize },
    /// The phone's screen, copied to this computer's clipboard from here.
    ScreenCopy { width: i32, height: i32, bytes: u64 },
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
/// Shows a new screenshot in the window (`true` when it copies it as well); `false` when the window is not in front.
type ShotCard = Rc<dyn Fn(&ScreenshotInfo, bool) -> bool>;

/// What a screenshot's Copy or Save says, in the Mac's words.
pub mod said {
    pub const NO_PHONE: &str = "Phone not connected";
    pub const TOO_LARGE: &str = "Too large to copy. Save it instead.";
    pub const COPYING: &str = "Copying…";
    pub const COPIED: &str = "Copied";
    pub const NOT_COPIED: &str = "Could not copy image";
    pub const SAVING: &str = "Saving…";
    pub const SAVED: &str = "Saved to Desktop";
    pub const NOT_SAVED: &str = "Could not save image";
    pub const NO_FOLDER: &str = "Desktop folder unavailable";
    /// Many Linux desktops have no such folder.
    pub const SAVED_ELSEWHERE: &str = "This computer has no Desktop folder: saved to Downloads/Conduit";
    // Saved without asking.
    pub const KEPT: &str = "Saved to Pictures";
    pub const NOT_KEPT: &str = "Could not save it to Pictures";
    pub const KEPT_LATER: &str = "Saved once the phone is back";
}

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
    shot_card: RefCell<Option<ShotCard>>,
    /// New pictures are saved one after the other.
    keeping: Arc<tokio::sync::Mutex<()>>,
    /// Pictures whose saving a lost connection cut off, and their entries: fetched once the phone is back.
    kept_later: RefCell<Vec<(ScreenshotInfo, u64)>>,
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
            shot_card: RefCell::new(None),
            keeping: Arc::default(),
            kept_later: RefCell::default(),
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
                    if active {
                        let late = this.kept_later.take();
                        late.into_iter().for_each(|(shot, id)| this.keep_picture(shot, id));
                    }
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
        self.kept_later.borrow_mut().clear();
        self.activity.borrow_mut().retain(|a| !matches!(a.what, Activity::Screenshot(..)));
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
        s.screenshot_popups || s.auto_copy_screenshots || s.save_new_pictures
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

    pub fn record_screen_copy(&self, picture: &gdk::Texture, bytes: usize) {
        self.record(Activity::ScreenCopy { width: picture.width(), height: picture.height(), bytes: bytes as u64 });
    }

    pub fn set_on_files(&self, f: impl Fn(Receipt) + 'static) {
        self.on_files.replace(Some(Rc::new(f)));
    }

    pub fn set_shot_card(&self, f: impl Fn(&ScreenshotInfo, bool) -> bool + 'static) {
        self.shot_card.replace(Some(Rc::new(f)));
    }

    /// Says on a screenshot's entry how its Copy or Save went.
    pub fn say_on_entry(&self, id: u64, words: &'static str) {
        if let Some(ActivityEntry { what: Activity::Screenshot(_, said), .. }) =
            self.activity.borrow_mut().iter_mut().find(|e| e.id == id)
        {
            *said = Some(words);
        }
        self.changed.notify();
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
        let (popups, auto_copy, keep) = {
            let s = self.ctx.settings.borrow();
            (s.screenshot_popups, s.auto_copy_screenshots, s.save_new_pictures)
        };
        if !popups && !auto_copy && !keep {
            return;
        }
        let entry = self.record(Activity::Screenshot(screenshot.clone(), None));
        if keep {
            self.keep_picture(screenshot.clone(), entry);
        }
        if !popups && !auto_copy {
            return;
        }
        if !popups {
            let (weak, photo) = (Rc::downgrade(self), policy::is_photo(&screenshot.vfs_path));
            return self.copy_screenshot(&screenshot, move |words| {
                if let Some(this) = weak.upgrade() {
                    this.set_status(match words {
                        said::COPIED if photo => "Photo copied",
                        said::COPIED => "Screenshot copied",
                        other => other,
                    });
                }
            });
        }
        let card = self.shot_card.borrow().clone();
        if card.is_some_and(|show| show(&screenshot, auto_copy)) {
            return;
        }
        let phone = self.ctx.hub.for_this_phone();
        if auto_copy {
            // Told once the copy ended, so that it does not promise one. Another phone may be in use by then.
            let (weak, shot) = (Rc::downgrade(self), screenshot.clone());
            self.copy_screenshot(&screenshot, move |words| {
                if let Some(this) = weak.upgrade().filter(|_| phone.is_current()) {
                    this.notice_screenshot(shot, Some(words), phone);
                }
            });
        } else {
            self.notice_screenshot(screenshot, None, phone);
        }
    }

    /// The preview while Conduit's window is not in front: a desktop notification with the same buttons.
    /// `phone` is the one it is from.
    fn notice_screenshot(self: &Rc<Self>, shot: ScreenshotInfo, copied: Option<&'static str>, phone: ForPhone) {
        let icon = png_from_preview(&shot.preview_jpeg);
        let body = shot_line(&shot, copied);
        let weak = Rc::downgrade(self);
        let title = policy::new_picture(&shot.vfs_path);
        self.notice(title, &body, icon, SHOT_ACTIONS.to_vec(), move |key| {
            let Some(this) = weak.upgrade() else { return };
            if !phone.is_current() {
                return this.ctx.toast(SWITCHED);
            }
            // The notification is gone by now. A saved picture shows itself in the file manager.
            let weak = weak.clone();
            let tell = move |words: &'static str| {
                if let Some(this) = weak.upgrade().filter(|_| words != said::SAVED) {
                    this.notice(title, words, None, Vec::new(), |_| {});
                }
            };
            match key {
                "copy" => this.copy_screenshot(&shot, tell),
                "save" => this.save_screenshot(&shot, tell),
                _ => {}
            }
        });
    }

    /// Reads the full screenshot and puts it on the clipboard (never sent back to the phone). `done` gets how it went.
    pub fn copy_screenshot(self: &Rc<Self>, s: &ScreenshotInfo, done: impl FnOnce(&'static str) + 'static) {
        if !self.connected.get() {
            return done(said::NO_PHONE);
        }
        if s.size_bytes > u64::from(policy::MAX_SCREENSHOT_BYTES) {
            return done(said::TOO_LARGE);
        }
        let path = s.vfs_path.clone();
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move {
                let bytes = c.vfs_read_file(path, policy::MAX_SCREENSHOT_BYTES).await?;
                // A large photo takes a second.
                Ok(tokio::task::spawn_blocking(move || super::hand_over::for_pasting(bytes)).await.ok().flatten())
            },
            move |r: Result<Option<Vec<u8>>, ConduitError>| {
                let Some(this) = weak.upgrade() else { return };
                match r {
                    Ok(None) => done(said::NOT_COPIED),
                    Ok(Some(png)) => {
                        this.clipboard.copy_image_then("image/png", png, |there| done(if there { said::COPIED } else { said::NOT_COPIED }));
                    }
                    Err(e) => {
                        log::info!("handoff: screenshot not copied: {}", kind(&e));
                        done(said::NOT_COPIED);
                    }
                }
            },
        );
    }

    /// Saves a new picture as it is into Pictures/Conduit, and says on its entry how that went. Nothing there is
    /// replaced, and nothing is ever deleted, here or on the phone.
    fn keep_picture(self: &Rc<Self>, shot: ScreenshotInfo, entry: u64) {
        let (weak, turn, s) = (Rc::downgrade(self), Arc::clone(&self.keeping), shot.clone());
        self.ctx.hub.call(
            move |c| async move {
                let _turn = turn.lock().await;
                let root = conduit_platform::paths::pictures_dir()
                    .map_err(|_| ConduitError::FileSystem { message: "there is no folder for pictures".into() })?;
                let name = policy::screenshot_name(&s.name, &s.mime);
                if policy::is_there(&root, &name, s.size_bytes, |p| std::fs::metadata(p).ok().map(|m| m.len())) {
                    return Ok(());
                }
                let dest = prepare_destination(&root, &name).await?;
                c.vfs_download_quietly(s.vfs_path, dest.to_string_lossy().into_owned()).await?;
                Ok(())
            },
            move |r: Result<(), ConduitError>| {
                let Some(this) = weak.upgrade() else { return };
                let words = match r {
                    Ok(()) => said::KEPT,
                    Err(e) if matches!(e, ConduitError::NotConnected) || !this.connected.get() => {
                        this.kept_later.borrow_mut().push((shot, entry));
                        said::KEPT_LATER
                    }
                    Err(e) => {
                        log::info!("handoff: picture not kept: {}", kind(&e));
                        said::NOT_KEPT
                    }
                };
                this.say_on_entry(entry, words);
            },
        );
    }

    /// Downloads the full screenshot to the Desktop and shows it in the file manager. `done` gets how it went.
    pub fn save_screenshot(self: &Rc<Self>, s: &ScreenshotInfo, done: impl FnOnce(&'static str) + 'static) {
        if !self.connected.get() {
            return done(said::NO_PHONE);
        }
        let name = policy::screenshot_name(&s.name, &s.mime);
        let remote = s.vfs_path.clone();
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move {
                let desktop = conduit_platform::paths::desktop_dir().ok();
                let Some((root, words)) = shot_folder(desktop, downloads_root().ok(), |p| p.is_dir()) else {
                    return Ok(None);
                };
                let dest = prepare_destination(&root, &name).await?;
                c.vfs_download_file(remote, dest.to_string_lossy().into_owned()).await?;
                Ok(Some((dest, words)))
            },
            move |r: Result<Option<(PathBuf, &'static str)>, ConduitError>| {
                let Some(this) = weak.upgrade() else { return };
                done(match r {
                    Ok(Some((dest, words))) => {
                        this.open_local(&dest, true);
                        words
                    }
                    Ok(None) => said::NO_FOLDER,
                    Err(e) => {
                        log::info!("handoff: screenshot not saved: {}", kind(&e));
                        said::NOT_SAVED
                    }
                });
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
                        return Ok((Vec::new(), Some(handoff_error(&e))));
                    }
                };
                let mut saved = Vec::new();
                let mut failure = None;
                let mut patience = Patience::new(&c, |_| {});
                for (i, (name, size)) in names.iter().zip(sizes).enumerate() {
                    let index = u16::try_from(i).unwrap_or(u16::MAX);
                    let take = || async {
                        let dest = prepare_destination(&root, name).await?;
                        c.handoff_download_shared(share_id, index, dest.to_string_lossy().into_owned(), size).await?;
                        Ok::<_, ConduitError>(dest)
                    };
                    match patience.copy(TransferDirection::ToMac, name, |_| take()).await {
                        Ok(dest) => saved.push(dest),
                        Err(e) => {
                            failure.get_or_insert_with(|| handoff_error(&e));
                            if patience.is_over() {
                                break;
                            }
                        }
                    }
                }
                // Only now: a file may be asked for twice.
                let _ = c.handoff_release_shared(share_id).await;
                Ok::<_, ConduitError>((saved, failure))
            },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                let (saved, failure) = match r {
                    Ok(v) => v,
                    Err(e) => (Vec::new(), Some(handoff_error(&e))),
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

    /// Where the files of a finished batch went that brings no result of its own (a copy from the Files page), and what
    /// went wrong: the core's own record of this session.
    pub fn copied(&self, b: &Batch) -> (Vec<PathBuf>, Option<String>) {
        let records = self.ctx.hub.client().map(|c| c.vfs_transfer_history()).unwrap_or_default();
        records_of(b, &records)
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

    /// The recording of a call that ended: its file, or that there is none.
    pub fn notice_call(self: &Rc<Self>, file: Option<PathBuf>) {
        let Some(file) = file else {
            return self.notice("The call was not recorded", crate::features::calls::sound::rules::NO_SOUND, None, Vec::new(), |_| {});
        };
        let body = display_name(&file);
        let r = Receipt { files: vec![file], total: 1, failure: None, can_open: true };
        let weak = Rc::downgrade(self);
        self.notice("Call recorded", &body, None, vec![("open", "Play"), ("show", "Show in folder")], move |key| {
            let (Some(this), Some(act)) = (weak.upgrade(), ReceiptAction::of(key)) else { return };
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
        self.send_url_then(raw, || {})
    }

    /// The same; `sent` runs once the phone has it.
    pub fn send_url_then(self: &Rc<Self>, raw: &str, sent_it: impl FnOnce() + 'static) -> bool {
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
                        sent_it();
                    }
                    Err(e) => this.set_status(link_not_sent(&e)),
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
                let (sent, failure) = upload(&c, paths).await;
                let mut open_error = None;
                if let [remote] = sent.as_slice() {
                    open_error = c.handoff_open_file(remote.clone()).await.err();
                }
                Ok::<_, ConduitError>((sent.len(), failure, open_error))
            },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                this.sending.set(false);
                let (sent, failure, open_error) = match r {
                    Ok(v) => v,
                    Err(e) => (0, Some(handoff_error(&e)), None),
                };
                this.set_status(sent_line(n, sent, failure, open_error.as_ref()));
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

/// How sending `n` files went: `sent` of them are there, `failure` is the first thing that went wrong,
/// and `open_error` is why the phone could not offer to open the one that was sent.
fn sent_line(n: usize, sent: usize, failure: Option<String>, open_error: Option<&ConduitError>) -> String {
    let there = "Saved to Download/Conduit on the phone";
    match (failure, sent) {
        (Some(f), 0) => format!("Not sent: {f}"),
        (Some(f), k) => format!("Sent {k} of {n}: {f}"),
        (None, 1) => match open_error {
            None => "Sent. Tap the notification on your phone to open it".to_owned(),
            Some(e) => format!("{there}. {}", handoff_error(e)),
        },
        (None, k) => format!("Sent {k} files to Download/Conduit on the phone"),
    }
}

fn link_not_sent(e: &ConduitError) -> String {
    match e {
        // No file is involved: this phone app knows no links yet.
        ConduitError::NotFound | ConduitError::Remote { status: 404 } => "Update Conduit on the phone to send links".to_owned(),
        _ => format!("Link not sent: {}", handoff_error(e)),
    }
}

/// Why a link or file did not get across, as the Mac words it.
fn handoff_error(e: &ConduitError) -> String {
    match e {
        ConduitError::Remote { status: 503 } => "Allow notifications for Conduit on the phone",
        ConduitError::NotFound | ConduitError::Remote { status: 404 } => "The phone no longer has that file",
        ConduitError::Remote { status: 403 } => "The phone refused that path",
        ConduitError::Remote { status: 507 } => "The phone is out of storage",
        ConduitError::Remote { status } => return format!("The phone answered with status {status}"),
        ConduitError::PermissionDenied { .. } => "On the phone, open Conduit › Setup and allow All files access",
        ConduitError::Conflict => "A file with that name already exists",
        ConduitError::InvalidArgument { .. } => "That item can't be sent",
        other => return error_text(other),
    }
    .to_owned()
}

/// The records of `b`: files that arrived here, and the first thing that went wrong.
fn records_of(b: &Batch, records: &[TransferItem]) -> (Vec<PathBuf>, Option<String>) {
    let span = b.started_ms - 1000..=b.ended_ms.unwrap_or(i64::MAX - 1000) + 1000;
    let own = |r: &&TransferItem| {
        let name = r.remote_path.rsplit('/').next().unwrap_or_default();
        let to_here = r.direction == TransferDirection::ToMac;
        span.contains(&r.timestamp_ms) && b.files.iter().any(|f| f.file.name == name && f.file.incoming == to_here)
    };
    let mut saved: Vec<PathBuf> = Vec::new();
    let mut why = None;
    for r in records.iter().filter(own) {
        match &r.error {
            Some(e) => why = Some(e.clone()),
            None if r.succeeded && r.direction == TransferDirection::ToMac => saved.push(PathBuf::from(&r.local_path)),
            None => {}
        }
    }
    saved.reverse();
    (saved, why)
}

/// Why one file stayed here, and whether the next one can still get through.
struct NotSent {
    why: String,
    fault: Fault,
}

impl NotSent {
    fn here(why: &str) -> NotSent {
        NotSent { why: why.to_owned(), fault: Fault::File }
    }

    fn of(e: &ConduitError) -> NotSent {
        NotSent { why: handoff_error(e), fault: e.fault() }
    }
}

impl Cause for NotSent {
    fn fault(&self) -> Fault {
        self.fault
    }
}

/// Sends `paths` one after another: the ones that got there, and the first thing that went wrong. An item that can't
/// be sent (a folder, say) does not hold up the rest; a phone that stays away does. `send` hears whether it is a repeat.
async fn send_each<F: std::future::Future<Output = Result<String, NotSent>>>(
    paths: Vec<PathBuf>,
    mut patience: Patience,
    send: impl Fn(PathBuf, bool) -> F,
) -> (Vec<String>, Option<String>) {
    let (mut sent, mut failure) = (Vec::new(), None);
    for p in paths {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match patience.copy(TransferDirection::ToPhone, &name, |again| send(p.clone(), again)).await {
            Ok(remote) => sent.push(remote),
            Err(e) => {
                failure.get_or_insert(e.why);
                if patience.is_over() {
                    break;
                }
            }
        }
    }
    (sent, failure)
}

/// Copies `paths` into `/Download/Conduit`: where those that got there are, and the first thing that went wrong.
pub(super) async fn upload(c: &Arc<conduit_ffi::ConduitClient>, paths: Vec<PathBuf>) -> (Vec<String>, Option<String>) {
    // Both fail harmlessly when the folders are there.
    let _ = c.vfs_mkdir("/Download".into()).await;
    let _ = c.vfs_mkdir(policy::PHONE_INBOX.into()).await;
    send_each(paths, Patience::new(c, |_| {}), |p, again| async move { send_one(c, &p, again).await }).await
}

/// Uploads one regular file to `/Download/Conduit`, retrying with a tagged name on conflict.
async fn send_one(c: &conduit_ffi::ConduitClient, path: &Path, again: bool) -> Result<String, NotSent> {
    let meta = tokio::fs::metadata(path).await.map_err(|_| NotSent::here("file not readable"))?;
    if !meta.is_file() {
        return Err(NotSent::here("only files can be sent, not folders"));
    }
    if meta.len() > policy::MAX_FILE_BYTES {
        return Err(NotSent::here("the file is larger than 4 GB"));
    }
    let local = path.to_string_lossy().into_owned();
    let base = policy::sanitize_name(&display_name(path), "File");
    let mut candidate = base.clone();
    for attempt in 0..4u32 {
        let remote = policy::join_path(policy::PHONE_INBOX, &candidate);
        match c.vfs_upload_file(local.clone(), remote.clone(), false).await {
            Ok(_) => return Ok(remote),
            Err(ConduitError::Conflict) if again && attempt == 0 && had_arrived(c, path, &remote).await => return Ok(remote),
            Err(ConduitError::Conflict) if attempt < 3 => {
                let tag = (policy::now_ms() as u32 ^ std::process::id().rotate_left(attempt)) & 0xFFFF;
                candidate = policy::tagged_name(&base, tag);
            }
            Err(e) => return Err(NotSent::of(&e)),
        }
    }
    Err(NotSent::here("a file with that name already exists"))
}

/// `Downloads/Conduit`, or an error to show when there is no home folder to put it in.
fn downloads_root() -> Result<PathBuf, ConduitError> {
    conduit_platform::paths::downloads_dir()
        .map_err(|_| ConduitError::FileSystem { message: "HOME is not set, so there is no Downloads folder".into() })
}

const SHOT_ACTIONS: [(&str, &str); 2] = [("copy", "Copy"), ("save", "Save to Desktop")];

/// "Screenshot_1.png · 1080 × 2408", and how the copy went that was made without asking.
fn shot_line(s: &ScreenshotInfo, copied: Option<&str>) -> String {
    let mut line = format!("{} · {} × {}", s.name, s.width, s.height);
    if let Some(words) = copied {
        line.push_str(&format!(" · {words}"));
    }
    line
}

/// Where a screenshot is saved, and what is said then: the Desktop, or `Downloads/Conduit` where there is none.
fn shot_folder(
    desktop: Option<PathBuf>,
    downloads: Option<PathBuf>,
    is_dir: impl Fn(&Path) -> bool,
) -> Option<(PathBuf, &'static str)> {
    let desktop = desktop.filter(|d| is_dir(d)).map(|d| (d, said::SAVED));
    desktop.or_else(|| downloads.map(|d| (d, said::SAVED_ELSEWHERE)))
}

/// Creates `root` (normal permissions: it is in the user's own folders) and picks a free name in it.
async fn prepare_destination(root: &Path, name: &str) -> Result<PathBuf, ConduitError> {
    tokio::fs::create_dir_all(root)
        .await
        .map_err(|_| ConduitError::FileSystem { message: "the folder for it can't be created".into() })?;
    policy::unique_destination(root, name, |p| p.exists())
        .ok_or_else(|| ConduitError::FileSystem { message: "no free file name for it".into() })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screenshot_goes_to_the_desktop_where_there_is_one() {
        let (desktop, downloads) = (PathBuf::from("/home/u/Desktop"), PathBuf::from("/home/u/Downloads/Conduit"));
        let to = |d: Option<&PathBuf>, l: Option<&PathBuf>, there: bool| shot_folder(d.cloned(), l.cloned(), |_| there);
        assert_eq!(to(Some(&desktop), Some(&downloads), true), Some((desktop.clone(), "Saved to Desktop")));
        assert_eq!(to(Some(&desktop), Some(&downloads), false), Some((downloads.clone(), said::SAVED_ELSEWHERE)));
        assert_eq!(to(None, Some(&downloads), true), Some((downloads, said::SAVED_ELSEWHERE)));
        assert_eq!(to(Some(&desktop), None, false), None);
    }

    #[test]
    fn what_the_phone_does_not_allow_is_said_by_its_name() {
        let denied = ConduitError::PermissionDenied { reason: String::new() };
        assert_eq!(sent_line(1, 0, Some(handoff_error(&denied)), None), "Not sent: On the phone, open Conduit › Setup and allow All files access");
        let quiet = ConduitError::Remote { status: 503 };
        assert_eq!(
            sent_line(1, 1, None, Some(&quiet)),
            "Saved to Download/Conduit on the phone. Allow notifications for Conduit on the phone"
        );
        assert_eq!(handoff_error(&ConduitError::Remote { status: 507 }), "The phone is out of storage");
        assert_eq!(handoff_error(&ConduitError::NotConnected), "Phone not connected");
        assert_eq!(link_not_sent(&ConduitError::Remote { status: 404 }), "Update Conduit on the phone to send links");
        assert_eq!(link_not_sent(&ConduitError::NotConnected), "Link not sent: Phone not connected");
    }

    #[test]
    fn a_finished_copy_says_where_it_went_and_what_went_wrong() {
        use crate::features::transfers::monitor::tests::row;
        use crate::features::transfers::monitor::FileState::{Done, Failed};
        let record = |name: &str, direction, at, error: Option<&str>| TransferItem {
            direction,
            remote_path: format!("/DCIM/{name}"),
            local_path: format!("/home/x/Downloads/Conduit/{name}"),
            bytes: 9,
            timestamp_ms: at,
            succeeded: error.is_none(),
            error: error.map(str::to_owned),
        };
        let (here, there) = (TransferDirection::ToMac, TransferDirection::ToPhone);
        let b = Batch { files: vec![row(1, 9, 9, Done), row(2, 1, 9, Failed)], started_ms: 5_000, ended_ms: Some(9_000), ..Batch::default() };
        // Newest first, as the core lists them.
        let records = [
            record("f1.bin", here, 30_000, Some("later")),
            record("f2.bin", here, 8_000, Some("no space")),
            record("f1.bin", here, 6_000, None),
            record("f1.bin", there, 6_000, Some("the other way")),
            record("other.bin", here, 6_000, None),
            record("f1.bin", here, 1_000, None),
        ];
        let (files, why) = records_of(&b, &records);
        assert_eq!((files, why.as_deref()), (vec![PathBuf::from("/home/x/Downloads/Conduit/f1.bin")], Some("no space")));
    }

    #[test]
    fn a_folder_dropped_first_does_not_stop_the_files() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("runtime");
        let run = |names: &[&str]| {
            rt.block_on(send_each(names.iter().map(PathBuf::from).collect(), crate::features::patience::in_vain(), |p, _| async move {
                match p.to_str() {
                    Some("folder") => Err(NotSent::here("only files can be sent, not folders")),
                    Some("cut") => Err(NotSent::of(&ConduitError::NotConnected)),
                    _ => Ok(p.display().to_string()),
                }
            }))
        };
        let (sent, failure) = run(&["folder", "a", "b"]);
        assert_eq!(sent, ["a", "b"]);
        assert_eq!(sent_line(3, sent.len(), failure, None), "Sent 2 of 3: only files can be sent, not folders");
        let (sent, failure) = run(&["a", "cut", "b"]);
        assert_eq!(sent, ["a"], "nothing more is tried without a phone");
        assert!(failure.is_some());
    }

    #[test]
    fn a_sentence_says_how_many_got_through() {
        assert_eq!(sent_line(1, 1, None, None), "Sent. Tap the notification on your phone to open it");
        assert_eq!(sent_line(3, 3, None, None), "Sent 3 files to Download/Conduit on the phone");
        let folder = Some("only files can be sent, not folders".to_owned());
        assert_eq!(sent_line(3, 2, folder.clone(), None), "Sent 2 of 3: only files can be sent, not folders");
        assert_eq!(sent_line(1, 0, folder, None), "Not sent: only files can be sent, not folders");
    }

    #[test]
    fn the_notification_offers_what_the_card_does() {
        assert_eq!(SHOT_ACTIONS.map(|(_, label)| label), ["Copy", "Save to Desktop"]);
        let shot = ScreenshotInfo {
            media_id: 1,
            vfs_path: String::new(),
            name: "Screenshot_1.png".into(),
            mime: "image/png".into(),
            size_bytes: 1,
            width: 1080,
            height: 2408,
            taken_ms: 0,
            preview_jpeg: Vec::new(),
        };
        assert_eq!(shot_line(&shot, None), "Screenshot_1.png · 1080 × 2408");
        assert_eq!(shot_line(&shot, Some(said::COPIED)), "Screenshot_1.png · 1080 × 2408 · Copied");
    }
}
