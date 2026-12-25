//! Clipboard transfer with the phone (port of `ClipboardController.swift`).
//!
//! * **Auto-Sync, desktop -> phone**: while Auto-Sync is on *and* the tunnel is Active, a watcher
//!   (`wl-paste --watch` on Wayland, a 1 s poll on X11; see `conduit_platform::clipboard`) reports
//!   each new selection. The content is read in a helper process, checked against the
//!   [`EchoGuard`] (our own writes and the last sent clip never bounce back) and against the
//!   private list (one-time codes copied from alerts), then sent with `clip_set_text` /
//!   `clip_set_image`. Whatever is on the clipboard when a session starts predates it and is
//!   never sent. Password-manager selections (`x-kde-passwordManagerHint`) are never read.
//! * **Auto-Sync, phone -> desktop**: the core's clipboard feed (`HubEvent::Clipboard`) is written
//!   locally with `wl-copy` / `xclip` (GDK as a fallback), the digest recorded first.
//! * **Manual** push / pull stay available whenever the phone is connected.
//!
//! The Clipboard page reads [`ClipboardSync::here`], [`ClipboardSync::there`] and
//! [`ClipboardSync::clips`] (what passed between the two lately, see [`crate::features::clips`]).
//! All three are forgotten when the screen locks, the phone changes or the app ends.
//!
//! Privacy: contents live only in memory and in the helper pipes; nothing is logged or put in a
//! status line except sizes.

use crate::client::{error_text, HubEvent, SWITCHED};
use crate::features::clips::{Clip, Clips, Side};
use crate::features::{policy, Observers};
use crate::state::Changes;
use crate::ui::Ctx;
use conduit_ffi::{ClipboardPushEvent, ConduitError};
use conduit_platform::clipboard::{
    digest, watcher_should_run, ClipDigest, ClipboardBackend, EchoGuard, MAX_IMAGE_BYTES, MAX_TEXT_BYTES,
};
use gtk::{gdk, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

/// One clipboard payload, in memory only. `Debug` shows sizes.
#[derive(Clone, PartialEq, Eq)]
pub enum Payload {
    Text(String),
    Image { mime: String, bytes: Vec<u8> },
}

impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Payload::Text(t) => write!(f, "Payload::Text(len={})", t.len()),
            Payload::Image { bytes, .. } => write!(f, "Payload::Image(len={})", bytes.len()),
        }
    }
}

impl Payload {
    pub fn digest(&self) -> ClipDigest {
        match self {
            Payload::Text(t) => digest(t.as_bytes()),
            Payload::Image { bytes, .. } => digest(bytes),
        }
    }

    fn describe(&self) -> String {
        match self {
            Payload::Text(t) => format!("{} characters", t.chars().count()),
            Payload::Image { bytes, .. } => format!("image, {}", crate::features::policy::format_bytes(bytes.len() as u64)),
        }
    }
}

/// What the watcher task reports to the main loop.
enum WatchMsg {
    /// What was on the clipboard when watching started (never sent).
    Baseline(Option<ClipDigest>),
    Changed(Payload),
    /// The helper exited (compositor without data-control, tool removed, ...).
    Stopped,
}

/// Remembered digests of private clips (one-time codes). Bounded, oldest dropped.
#[derive(Debug, Default)]
pub struct PrivateDigests(VecDeque<ClipDigest>);

impl PrivateDigests {
    const CAPACITY: usize = 32;

    pub fn insert(&mut self, d: ClipDigest) {
        if self.0.contains(&d) {
            return;
        }
        if self.0.len() == Self::CAPACITY {
            self.0.pop_front();
        }
        self.0.push_back(d);
    }

    pub fn contains(&self, d: &ClipDigest) -> bool {
        self.0.contains(d)
    }
}

/// Auto-Sync send decision on the main thread (pure, for tests).
pub fn should_auto_send(
    autosync: bool,
    connected: bool,
    private: &PrivateDigests,
    guard: &mut EchoGuard,
    d: &ClipDigest,
) -> bool {
    autosync && !private.contains(d) && guard.should_send(d, connected)
}

/// What is on this computer's clipboard, as far as Conduit may look.
#[derive(Debug, Clone, Default)]
pub enum Here {
    /// Not looked yet.
    #[default]
    Unknown,
    Empty,
    /// A password manager marked it as secret: never read.
    Concealed,
    Clip(Rc<Clip>),
}

pub struct ClipboardSync {
    ctx: Ctx,
    backend: Option<ClipboardBackend>,
    guard: RefCell<EchoGuard>,
    /// Texts the embedded phone view put on the phone itself: their echo stays out of here.
    from_view: RefCell<EchoGuard>,
    private: RefCell<PrivateDigests>,
    watcher: RefCell<Option<tokio::task::AbortHandle>>,
    /// Bumped whenever the watcher is replaced; stale messages are dropped.
    watch_gen: Cell<u64>,
    connected: Cell<bool>,
    status: RefCell<Option<String>>,
    busy: Cell<bool>,
    next_clip: Cell<u64>,
    here: RefCell<Here>,
    there: RefCell<Option<Rc<Clip>>>,
    clips: RefCell<Clips>,
    /// Drops old clips; runs only while there are some.
    expiry: Cell<bool>,
    pub changed: Observers,
    /// [`Self::here`], [`Self::there`] or [`Self::clips`] changed.
    pub clips_changed: Observers,
}

impl ClipboardSync {
    pub fn start(ctx: &Ctx) -> Rc<Self> {
        let this = Rc::new(Self {
            ctx: ctx.clone(),
            backend: ClipboardBackend::detect(),
            guard: RefCell::new(EchoGuard::new()),
            from_view: RefCell::new(EchoGuard::new()),
            private: RefCell::new(PrivateDigests::default()),
            watcher: RefCell::new(None),
            watch_gen: Cell::new(0),
            connected: Cell::new(false),
            status: RefCell::new(None),
            busy: Cell::new(false),
            next_clip: Cell::new(1),
            here: RefCell::default(),
            there: RefCell::new(None),
            clips: RefCell::default(),
            expiry: Cell::new(false),
            changed: Observers::default(),
            clips_changed: Observers::default(),
        });
        if crate::design::demo::enabled() {
            this.fill_samples();
        } else {
            this.watch_lock();
        }
        if this.backend.is_none() {
            log::info!("clipboard: no wl-clipboard or xclip; Auto-Sync from this computer is off");
        }
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            let Some(this) = weak.upgrade() else { return };
            match ev {
                HubEvent::Clipboard(e) => this.received(e),
                HubEvent::ClientChanged(false) => this.set_connected(false),
                HubEvent::PhoneChanged => this.forget_clips(),
                _ => {}
            }
        });
        let weak = Rc::downgrade(&this);
        ctx.state.listen(move |d, ch| {
            let Some(this) = weak.upgrade() else { return };
            if ch.contains(Changes::SESSION) {
                this.set_connected(d.is_active());
            }
            if ch.contains(Changes::SETTINGS) {
                this.configure();
            }
        });
        this
    }

    fn autosync(&self) -> bool {
        self.ctx.settings.borrow().clipboard_autosync
    }

    /// `true` when a clipboard tool (wl-clipboard or xclip) is usable.
    pub fn has_backend(&self) -> bool {
        self.backend.is_some()
    }

    pub fn is_watching(&self) -> bool {
        self.watcher.borrow().is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.busy.get()
    }

    /// The latest status (never content), for the Alerts page's handoff card.
    pub fn status(&self) -> Option<String> {
        self.status.borrow().clone()
    }

    fn set_status(&self, s: impl Into<String>) {
        *self.status.borrow_mut() = Some(s.into());
        self.changed.notify();
    }

    fn set_connected(self: &Rc<Self>, active: bool) {
        if self.connected.replace(active) == active {
            return;
        }
        if !active {
            self.guard.borrow_mut().reset();
        }
        // Restart on every session start so the baseline is taken fresh (R-04).
        self.stop_watcher();
        self.configure();
    }

    /// Starts or stops the desktop watcher for the current setting and connection.
    fn configure(self: &Rc<Self>) {
        let run = watcher_should_run(self.autosync(), self.connected.get()) && self.backend.is_some();
        if run == self.is_watching() {
            return;
        }
        if run {
            self.start_watcher();
        } else {
            self.stop_watcher();
        }
        self.changed.notify();
    }

    fn stop_watcher(&self) {
        if let Some(h) = self.watcher.borrow_mut().take() {
            h.abort();
        }
        self.watch_gen.set(self.watch_gen.get().wrapping_add(1));
    }

    fn start_watcher(self: &Rc<Self>) {
        let Some(backend) = self.backend.clone() else { return };
        let gen = self.watch_gen.get().wrapping_add(1);
        self.watch_gen.set(gen);
        let (tx, rx) = async_channel::bounded::<WatchMsg>(4);
        let task = self.ctx.hub.runtime().spawn(async move {
            let baseline = read_payload(&backend).await.ok().map(|p| p.digest());
            if tx.send(WatchMsg::Baseline(baseline)).await.is_err() {
                return;
            }
            let mut watch = match backend.watch() {
                Ok(w) => w,
                Err(e) => {
                    log::warn!("clipboard: watcher failed to start ({})", kind_of(&e));
                    let _ = tx.send(WatchMsg::Stopped).await;
                    return;
                }
            };
            while watch.recv().await.is_some() {
                if let Ok(p) = read_payload(&backend).await {
                    if tx.send(WatchMsg::Changed(p)).await.is_err() {
                        return;
                    }
                }
            }
            let _ = tx.send(WatchMsg::Stopped).await;
        });
        *self.watcher.borrow_mut() = Some(task.abort_handle());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                let Some(this) = weak.upgrade() else { return };
                if this.watch_gen.get() != gen {
                    return;
                }
                this.on_watch(msg);
            }
        });
        log::info!("clipboard: Auto-Sync watcher started");
    }

    fn on_watch(self: &Rc<Self>, msg: WatchMsg) {
        match msg {
            WatchMsg::Baseline(Some(d)) => self.guard.borrow_mut().record_sent(d),
            WatchMsg::Baseline(None) => {}
            WatchMsg::Stopped => {
                self.watcher.borrow_mut().take();
                self.set_status("Clipboard watching stopped (does the compositor support wlr-data-control?)");
            }
            WatchMsg::Changed(p) => {
                let d = p.digest();
                self.set_here(Here::Clip(self.clip(Side::Here, p.clone())));
                let send = should_auto_send(
                    self.autosync(),
                    self.connected.get(),
                    &self.private.borrow(),
                    &mut self.guard.borrow_mut(),
                    &d,
                );
                if send {
                    self.send(p, true);
                }
            }
        }
    }

    /// Sends `p` to the phone. `auto` sends record the digest so repeats are skipped.
    fn send(self: &Rc<Self>, p: Payload, auto: bool) {
        let d = p.digest();
        let what = p.describe();
        let clip = self.clip(Side::Here, p.clone());
        let weak = Rc::downgrade(self);
        if !auto {
            self.busy.set(true);
            self.set_status("Sending clipboard…");
        }
        self.ctx.hub.call(
            move |c| async move {
                match p {
                    Payload::Text(t) => c.clip_set_text(t).await,
                    Payload::Image { mime, bytes } => c.clip_set_image(mime, bytes).await,
                }
            },
            move |r: Result<(), ConduitError>| {
                let Some(this) = weak.upgrade() else { return };
                this.busy.set(false);
                match r {
                    Ok(()) => {
                        this.guard.borrow_mut().record_sent(d);
                        this.remember(clip);
                        this.set_status(format!("Sent to phone ({what})"));
                    }
                    Err(e) => this.set_status(format!("Clipboard not sent: {}", error_text(&e))),
                }
            },
        );
    }

    /// Manual "Send clipboard to phone": reads the desktop clipboard and sends it, even if it was
    /// sent before. Password-manager selections are still never read.
    pub fn push_to_phone(self: &Rc<Self>) {
        if !self.connected.get() {
            return self.set_status("Phone not connected");
        }
        let Some(backend) = self.backend.clone() else {
            return self.set_status("Install wl-clipboard (Wayland) or xclip (X11) to send the clipboard");
        };
        self.busy.set(true);
        self.changed.notify();
        let (weak, phone) = (Rc::downgrade(self), self.ctx.hub.for_this_phone());
        self.ctx.hub.spawn(async move { read_payload(&backend).await }, move |p: Result<Payload, Unsent>| {
            let Some(this) = weak.upgrade() else { return };
            this.busy.set(false);
            match p {
                Ok(_) if !phone.is_current() => this.set_status(SWITCHED),
                Ok(p) => this.send(p, false),
                Err(why) => this.set_status(why.words()),
            }
        });
    }

    /// Manual "Get phone clipboard": text first, then an image.
    pub fn pull_from_phone(self: &Rc<Self>) {
        if !self.connected.get() {
            return self.set_status("Phone not connected");
        }
        self.busy.set(true);
        self.set_status("Getting the phone clipboard…");
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            |c| async move {
                match c.clip_get_text().await {
                    Ok(t) if !t.is_empty() => Ok(Payload::Text(t)),
                    Ok(_) | Err(ConduitError::Remote { status: 404 }) => {
                        let img = c.clip_get_image().await?;
                        Ok(Payload::Image { mime: img.mime, bytes: img.bytes })
                    }
                    Err(e) => Err(e),
                }
            },
            move |r: Result<Payload, ConduitError>| {
                let Some(this) = weak.upgrade() else { return };
                this.busy.set(false);
                match r {
                    Ok(p) => {
                        let what = p.describe();
                        this.remember(this.clip(Side::Phone, p.clone()));
                        this.write_local(p);
                        this.set_status(format!("Copied from phone ({what})"));
                    }
                    Err(ConduitError::Remote { status: 404 }) => this.set_status("The phone clipboard is empty"),
                    Err(e) => this.set_status(format!("Couldn't read the phone clipboard: {}", error_text(&e))),
                }
            },
        );
    }

    /// A phone clipboard change from the core feed (Auto-Sync, phone -> desktop).
    fn received(self: &Rc<Self>, e: &ClipboardPushEvent) {
        let p = match e {
            ClipboardPushEvent::Text { text } if !text.is_empty() && text.len() <= MAX_TEXT_BYTES => {
                Payload::Text(text.clone())
            }
            ClipboardPushEvent::Image { mime, bytes } if !bytes.is_empty() && bytes.len() <= MAX_IMAGE_BYTES => {
                Payload::Image { mime: mime.clone(), bytes: bytes.clone() }
            }
            _ => return,
        };
        let clip = self.clip(Side::Phone, p.clone());
        if !self.autosync() {
            // Only for the page: nothing is kept of it and this clipboard stays as it is.
            self.there.replace(Some(clip));
            return self.clips_changed.notify();
        }
        if self.from_view.borrow_mut().is_echo(&p.digest()) {
            self.there.replace(Some(clip));
            return self.clips_changed.notify();
        }
        self.remember(clip);
        self.write_local(p);
    }

    /// `text` was typed or pasted through the phone's clipboard by the embedded view: the change the
    /// phone reports in the next seconds must not replace what is on this clipboard.
    pub fn expect_from_phone(&self, text: &str) {
        self.from_view.borrow_mut().record_write(digest(text.as_bytes()));
    }

    /// Writes `p` to the desktop clipboard, recording it first so it never bounces back.
    pub fn write_local(&self, p: Payload) {
        self.write_local_then(p, |_| {});
    }

    /// The same; `done` hears whether it is there now.
    fn write_local_then(&self, p: Payload, done: impl FnOnce(bool) + 'static) {
        self.guard.borrow_mut().record_write(p.digest());
        self.set_here(Here::Clip(self.clip(Side::Here, p.clone())));
        match self.backend.clone() {
            Some(backend) => {
                let fallback = p.clone();
                self.ctx.hub.spawn(
                    async move {
                        match &p {
                            Payload::Text(t) => backend.write_text(t).await.is_ok(),
                            Payload::Image { mime, bytes } => backend.write_image(mime, bytes).await.is_ok(),
                        }
                    },
                    move |ok: bool| {
                        done(ok || write_gdk(&fallback));
                    },
                );
            }
            None => done(write_gdk(&p)),
        }
    }

    /// Copies text that must never be auto-sent (a one-time code).
    pub fn copy_private(&self, text: &str) {
        self.mark_private(text);
        self.write_local(Payload::Text(text.to_owned()));
    }

    /// Remembers `text` (an OTP shown in an alert) as private: Auto-Sync never sends it, however
    /// it reaches the clipboard (the notification daemon's Copy action uses GDK directly).
    pub fn mark_private(&self, text: &str) {
        self.private.borrow_mut().insert(digest(text.as_bytes()));
    }

    // ---- What the Clipboard page shows ----

    fn clip(&self, from: Side, p: Payload) -> Rc<Clip> {
        let id = self.next_clip.get();
        self.next_clip.set(id + 1);
        let private = self.private.borrow().contains(&p.digest());
        Rc::new(Clip::new(id, from, policy::now_ms(), private, p))
    }

    pub fn here(&self) -> Here {
        self.here.borrow().clone()
    }

    /// The last thing known to be on the phone's clipboard.
    pub fn there(&self) -> Option<Rc<Clip>> {
        self.there.borrow().clone()
    }

    /// What passed between the phone and this computer lately, newest first.
    pub fn clips(&self) -> Vec<Rc<Clip>> {
        self.clips.borrow().list()
    }

    fn set_here(&self, h: Here) {
        self.here.replace(h);
        self.clips_changed.notify();
    }

    /// `clip` just went from one side to the other: both have it now.
    fn remember(self: &Rc<Self>, clip: Rc<Clip>) {
        self.there.replace(Some(Rc::clone(&clip)));
        self.clips.borrow_mut().push(clip);
        if !self.expiry.replace(true) {
            let weak = Rc::downgrade(self);
            glib::timeout_add_seconds_local(60, move || {
                let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
                if this.clips.borrow_mut().expire(policy::now_ms()) {
                    this.clips_changed.notify();
                }
                let more = !this.clips.borrow().is_empty();
                this.expiry.set(more);
                if more { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }
        self.clips_changed.notify();
    }

    /// Looks at this computer's clipboard for the page. Password-manager entries are never read.
    pub fn look_here(self: &Rc<Self>) {
        let Some(backend) = self.backend.clone().filter(|_| !crate::design::demo::enabled()) else { return };
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(
            async move {
                match backend.list_types().await {
                    Ok(t) if conduit_platform::clipboard::is_concealed(&t) => None,
                    Ok(_) => Some(read_payload(&backend).await.ok()),
                    Err(_) => Some(None),
                }
            },
            move |r: Option<Option<Payload>>| {
                let Some(this) = weak.upgrade() else { return };
                let same = |p: &Payload| matches!(&*this.here.borrow(), Here::Clip(c) if c.payload() == p);
                match r {
                    None => this.set_here(Here::Concealed),
                    Some(None) => this.set_here(Here::Empty),
                    Some(Some(p)) if same(&p) => {}
                    Some(Some(p)) => this.set_here(Here::Clip(this.clip(Side::Here, p))),
                }
            },
        );
    }

    /// Asks for the phone's clipboard for the page, without copying it and without a message when
    /// Android refuses (it only answers while the Conduit app is open on the phone).
    pub fn look_there(self: &Rc<Self>) {
        if !self.connected.get() || self.there.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            |c| async move { c.clip_get_text().await },
            move |r: Result<String, ConduitError>| {
                let (Some(this), Ok(t)) = (weak.upgrade(), r) else { return };
                if !t.is_empty() && this.there.borrow().is_none() {
                    let clip = this.clip(Side::Phone, Payload::Text(t));
                    this.there.replace(Some(clip));
                    this.clips_changed.notify();
                }
            },
        );
    }

    /// Copies `clip` here. Codes and secrets are marked private, so Auto-Sync never sends them on.
    pub fn copy_clip(&self, clip: &Clip) {
        if let (true, Payload::Text(t)) = (clip.kind.is_masked(), clip.payload()) {
            return self.copy_private(t);
        }
        self.write_local(clip.payload().clone());
    }

    /// Puts `clip` on the phone's clipboard.
    pub fn send_clip(self: &Rc<Self>, clip: &Clip) {
        if crate::design::demo::enabled() {
            return self.set_status("Sample clip: nothing was sent");
        }
        if !self.connected.get() {
            return self.set_status("Phone not connected");
        }
        self.send(clip.payload().clone(), false);
    }

    pub fn forget_clip(&self, id: u64) {
        self.clips.borrow_mut().remove(id);
        self.clips_changed.notify();
    }

    pub fn clear_clips(&self) {
        self.clips.borrow_mut().clear();
        self.clips_changed.notify();
    }

    /// Forgets everything the page shows: the screen locked, another phone took over, or the app ends.
    pub fn forget_clips(&self) {
        self.here.take();
        self.there.take();
        self.clear_clips();
    }

    /// The screen locked: whoever unlocks it next need not be the one who copied.
    fn watch_lock(self: &Rc<Self>) {
        let (tx, rx) = async_channel::bounded::<()>(1);
        self.ctx.hub.runtime().spawn(async move {
            let mut locks = conduit_platform::screen_lock::watch();
            while locks.recv().await.is_some() {
                if tx.send(()).await.is_err() {
                    return;
                }
            }
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while rx.recv().await.is_ok() {
                let Some(this) = weak.upgrade() else { return };
                this.forget_clips();
            }
        });
    }

    /// Labelled samples for demo and screenshot runs.
    fn fill_samples(self: &Rc<Self>) {
        let min = 60_000;
        let now = policy::now_ms();
        let clip = |id: u64, from: Side, ago: i64, t: &str| Rc::new(Clip::new(id, from, now - ago * min, false, Payload::Text(t.to_owned())));
        let first = clip(1, Side::Phone, 2, "Sample: platform 4, coach B, 18:25");
        self.there.replace(Some(Rc::clone(&first)));
        self.here.replace(Here::Clip(clip(2, Side::Here, 1, "Sample note\nBring the tickets and the blue folder")));
        let mut list = self.clips.borrow_mut();
        for c in [
            clip(6, Side::Here, 48, "Sample street 12, 1010 Sampletown"),
            clip(5, Side::Phone, 31, "https://example.com/sample/article?ref=share"),
            clip(4, Side::Here, 17, "Sample-Pa55word!x"),
            clip(3, Side::Phone, 9, "482913"),
            first,
        ] {
            list.push(c);
        }
        self.next_clip.set(10);
    }

    /// Copies an image (a screenshot) without sending it back to the phone; `done` hears whether it is on the
    /// clipboard now.
    pub fn copy_image_then(&self, mime: &str, bytes: Vec<u8>, done: impl FnOnce(bool) + 'static) {
        self.write_local_then(Payload::Image { mime: mime.to_owned(), bytes }, done);
    }

    /// Copies files for a file manager to paste. Their addresses never go to the phone: some tools offer the list as
    /// text too, and Auto-Sync would send that.
    pub fn copy_files(&self, files: &[std::path::PathBuf]) {
        let list = conduit_platform::clipboard::uri_list(files);
        self.mark_private(&list);
        let gdk = |list: &str| {
            if let Some(d) = gdk::Display::default() {
                let bytes = glib::Bytes::from(list.as_bytes());
                let files = gdk::ContentProvider::for_bytes(conduit_platform::clipboard::URI_LIST, &bytes);
                let _ = d.clipboard().set_content(Some(&files));
            }
        };
        let Some(backend) = self.backend.clone() else { return gdk(&list) };
        let fallback = list.clone();
        self.ctx.hub.spawn(async move { backend.write_files(&list).await.is_ok() }, move |ok: bool| {
            if !ok {
                gdk(&fallback);
            }
        });
    }

    /// Copies ordinary text (a link or a text share from the phone).
    pub fn copy_text(&self, text: &str) {
        self.write_local(Payload::Text(text.to_owned()));
    }
}

/// Why there is nothing to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unsent {
    /// Empty, concealed or unreadable.
    Nothing,
    TooLarge,
}

impl Unsent {
    fn of(e: &conduit_platform::clipboard::ClipboardError) -> Unsent {
        match e {
            conduit_platform::clipboard::ClipboardError::TooLarge { .. } => Unsent::TooLarge,
            _ => Unsent::Nothing,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Unsent::Nothing => "Nothing to send (the clipboard is empty or holds a password)",
            Unsent::TooLarge => "Too large for the phone (text up to 256 KB, pictures up to 8 MB)",
        }
    }
}

/// Reads what to send: text when offered, else an image.
async fn read_payload(backend: &ClipboardBackend) -> Result<Payload, Unsent> {
    match backend.read_text().await {
        Ok(Some(t)) if !t.is_empty() => return Ok(Payload::Text(t)),
        Ok(_) => {}
        Err(e) => return Err(Unsent::of(&e)),
    }
    match backend.read_image().await {
        Ok(Some((mime, bytes))) => Ok(Payload::Image { mime, bytes }),
        Ok(None) => Err(Unsent::Nothing),
        Err(e) => Err(Unsent::of(&e)),
    }
}

fn kind_of(e: &conduit_platform::clipboard::ClipboardError) -> &'static str {
    use conduit_platform::clipboard::ClipboardError as E;
    match e {
        E::Unavailable => "unavailable",
        E::Io(_) => "io",
        E::Helper(_) => "helper",
        E::Timeout => "timeout",
        E::TooLarge { .. } => "too large",
        E::NotUtf8 => "not utf-8",
    }
}

/// GDK fallback. Wayland takes it only from a window that has the keyboard: `false` when none has.
fn write_gdk(p: &Payload) -> bool {
    let Some(display) = gdk::Display::default() else { return false };
    match p {
        Payload::Text(t) => display.clipboard().set_text(t),
        Payload::Image { bytes, .. } => {
            let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from(bytes)) else { return false };
            display.clipboard().set_texture(&tex);
        }
    }
    !display.backend().is_wayland() || gtk::Window::list_toplevels().iter().any(|w| w.downcast_ref::<gtk::Window>().is_some_and(|w| w.is_active()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clipboard_over_the_limit_is_not_called_empty() {
        use conduit_platform::clipboard::ClipboardError as E;
        assert_eq!(Unsent::of(&E::TooLarge { limit: MAX_TEXT_BYTES }), Unsent::TooLarge);
        assert_eq!(Unsent::of(&E::Timeout), Unsent::Nothing);
        assert!(Unsent::TooLarge.words().starts_with("Too large for the phone"));
        assert_eq!((MAX_TEXT_BYTES / 1024, MAX_IMAGE_BYTES / 1024 / 1024), (256, 8), "as the words say");
        assert!(conduit_platform::clipboard::MAX_LOCAL_IMAGE_BYTES >= policy::MAX_SCREENSHOT_BYTES as usize, "any screenshot can be copied");
    }

    #[test]
    fn payload_debug_is_redacted() {
        let p = Payload::Text("hunter2".into());
        assert!(!format!("{p:?}").contains("hunter2"));
        let i = Payload::Image { mime: "image/png".into(), bytes: vec![1, 2, 3] };
        assert_eq!(format!("{i:?}"), "Payload::Image(len=3)");
    }

    #[test]
    fn auto_send_respects_setting_connection_echo_and_private() {
        let mut guard = EchoGuard::new();
        let mut private = PrivateDigests::default();
        let a = digest(b"a");
        assert!(!should_auto_send(false, true, &private, &mut guard, &a));
        assert!(!should_auto_send(true, false, &private, &mut guard, &a));
        assert!(should_auto_send(true, true, &private, &mut guard, &a));
        guard.record_sent(a);
        assert!(!should_auto_send(true, true, &private, &mut guard, &a), "repeat");
        let b = digest(b"b");
        guard.record_write(b);
        assert!(!should_auto_send(true, true, &private, &mut guard, &b), "echo");
        let otp = digest(b"123456");
        private.insert(otp);
        assert!(!should_auto_send(true, true, &private, &mut guard, &otp), "private");
    }

    #[test]
    fn private_digests_are_bounded() {
        let mut p = PrivateDigests::default();
        for i in 0..40u8 {
            p.insert(digest(&[i]));
        }
        assert!(!p.contains(&digest(&[0])));
        assert!(p.contains(&digest(&[39])));
        p.insert(digest(&[39]));
        assert_eq!(p.0.len(), PrivateDigests::CAPACITY);
    }
}
