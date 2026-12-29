//! What can be done with phone files, without a view: jobs with progress and Cancel (uploads,
//! downloads, drags out), the questions before a change, moves with Undo. Files and Photos share
//! one [`Ops`], so a download started in one is listed in the other.
//!
//! Every answer that arrives late (a dialog, a picker, a drop) is checked against the phone it was
//! asked about ([`Ops::same_phone`], [`alerts::confirm`], [`alerts::one_phone`]): a delete, a
//! rename or an upload never lands on the phone Conduit switched to meanwhile.

use super::copy::*;
use super::demo::{demo_transfers, DEMO_NOW_MS};
use super::thumbs::Thumbs;
use super::*;
use crate::client::SWITCHED;
use crate::features::Features;
use crate::ui::alerts::{confirm, files_of, one_phone, Link, LinkWatch};
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_ffi::{ActiveTransferItem, ConduitClient, TransferDirection, TransferState};
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpsEvent {
    /// Something on the phone changed: read again what is on screen.
    Changed,
    /// A job started or ended.
    Jobs,
}

/// One line of the transfers list: a job of ours, or a file the core copies for someone else (a
/// share from the phone, the mount).
pub(crate) struct Transfer {
    /// Stays the same while it runs.
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) up: bool,
    /// 0 to 1.
    pub(crate) part: f64,
    /// `42 MB/s`, `Done`, `Failed` or nothing.
    pub(crate) rate: String,
    pub(crate) detail: String,
    pub(crate) state: TransferState,
    /// Stops it, where that is possible.
    pub(crate) abort: Option<crate::features::transfers::copies::Stop>,
}

/// Shows (or takes away) the line that says what a drop will do.
pub(crate) type Hint = Rc<dyn Fn(Option<&str>)>;

pub(crate) struct Ops {
    pub(crate) ctx: Ctx,
    pub(crate) f: Rc<Features>,
    pub(crate) demo: bool,
    pub(crate) link: Rc<LinkWatch>,
    pub(crate) thumbs: Rc<Thumbs>,
    pub(crate) jobs: RefCell<Vec<Job>>,
    next_job: Cell<u64>,
    reserved: Reserved,
    /// The phone files a drag that started here carries.
    pub(crate) dragging: RefCell<Option<Vec<FileItem>>>,
    /// Select (and scroll to) this path once it is listed.
    pub(crate) reveal: RefCell<Option<String>>,
    listeners: RefCell<Vec<Rc<dyn Fn(OpsEvent)>>>,
}

impl Ops {
    /// The one the pages share.
    pub(crate) fn shared(ctx: &Ctx) -> Rc<Ops> {
        thread_local! {
            static ONE: RefCell<Weak<Ops>> = const { RefCell::new(Weak::new()) };
        }
        let held = ONE.with(|o| o.borrow().upgrade());
        if let Some(o) = held {
            return o;
        }
        let demo = crate::design::demo::enabled();
        let o = Rc::new(Ops {
            ctx: ctx.clone(),
            f: crate::features::start(ctx),
            demo,
            link: LinkWatch::new(ctx, demo),
            thumbs: Thumbs::new(ctx, demo),
            jobs: RefCell::default(),
            next_job: Cell::new(1),
            reserved: Reserved::default(),
            dragging: RefCell::new(None),
            reveal: RefCell::new(None),
            listeners: RefCell::default(),
        });
        ONE.with(|x| x.replace(Rc::downgrade(&o)));
        o
    }

    pub(crate) fn connect(&self, f: impl Fn(OpsEvent) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    fn tell(&self, ev: OpsEvent) {
        let fs: Vec<Rc<dyn Fn(OpsEvent)>> = self.listeners.borrow().iter().map(Rc::clone).collect();
        for f in fs {
            f(ev);
        }
    }

    /// Another phone is the active one: jobs stop, and a drag that is still on its way carries
    /// files of the phone that was left.
    pub(crate) fn forget(&self) {
        self.dragging.replace(None);
        self.reveal.replace(None);
        for j in self.jobs.borrow().iter() {
            j.abort.abort();
        }
        self.thumbs.clear();
    }

    /// A copy stands still until the phone is back.
    pub(crate) fn waits_for_phone(&self) -> bool {
        self.jobs.borrow().iter().any(|j| lock(&j.progress).is_waiting)
    }

    /// What is being copied now, our jobs first. Cheap: may be polled twice a second.
    pub(crate) fn transfer_list(&self) -> Vec<Transfer> {
        let active: Vec<ActiveTransferItem> =
            if self.demo { demo_transfers() } else { self.ctx.hub.client().map(|c| c.vfs_active_transfers()).unwrap_or_default() };
        let now = policy::now_ms();
        let mut out = Vec::new();
        let mut covered: HashSet<u64> = HashSet::new();
        for j in self.jobs.borrow().iter() {
            let pr = lock(&j.progress).clone();
            let up = if j.up { TransferDirection::ToPhone } else { TransferDirection::ToMac };
            let cur = active.iter().find(|t| t.state == TransferState::Running && t.direction == up && t.name == pr.current);
            if let Some(t) = cur {
                covered.insert(t.id);
            }
            let part = cur.filter(|t| t.total_bytes > 0).map_or(0.0, |t| t.done_bytes as f64 / t.total_bytes as f64);
            let detail = match pr.total {
                _ if pr.is_waiting => "Waiting for the phone…".to_owned(),
                0 => "Preparing…".to_owned(),
                1 => cur.map(|t| format!("{} of {}", policy::format_bytes(t.done_bytes), policy::format_bytes(t.total_bytes))).unwrap_or_default(),
                n => format!("{} of {} files", group_digits((pr.done + 1).min(n)), group_digits(n)),
            };
            out.push(Transfer {
                key: format!("job{}", j.id),
                title: j.title.clone(),
                up: j.up,
                part: if pr.total == 0 { 0.0 } else { ((pr.done as f64 + part) / pr.total as f64).clamp(0.0, 1.0) },
                rate: cur.and_then(|t| policy::transfer_rate(t.done_bytes, t.started_ms, now)).unwrap_or_default(),
                detail,
                state: TransferState::Running,
                abort: Some(j.abort.clone()),
            });
        }
        for t in active.iter().filter(|t| !covered.contains(&t.id)) {
            // The user stopped it: that is no failure to list.
            let failed = t.state == TransferState::Failed;
            if failed && self.f.transfers.copies.was_cancelled(&t.name, t.direction == TransferDirection::ToPhone) {
                continue;
            }
            let part = if t.total_bytes > 0 { t.done_bytes as f64 / t.total_bytes as f64 } else { 0.0 };
            let (part, rate) = match t.state {
                TransferState::Running if t.waiting => (part, String::new()),
                TransferState::Running => (part, policy::transfer_rate(t.done_bytes, t.started_ms, now).unwrap_or_default()),
                TransferState::Done => (1.0, "Done".to_owned()),
                TransferState::Failed => (part, "Failed".to_owned()),
            };
            out.push(Transfer {
                key: format!("t{}", t.id),
                title: t.name.clone(),
                up: t.direction == TransferDirection::ToPhone,
                part: part.clamp(0.0, 1.0),
                rate,
                detail: if t.waiting {
                    "Waiting for the phone…".to_owned()
                } else {
                    format!("{} of {}", policy::format_bytes(t.done_bytes), policy::format_bytes(t.total_bytes))
                },
                state: t.state,
                abort: None,
            });
        }
        out
    }

    /// Opens a file with this computer's default app (risky types are only shown in their
    /// folder). A mounted phone opens the real file, so edits are saved to it.
    pub(crate) fn open_file(self: &Rc<Self>, item: &FileItem) {
        if item.is_dir || !self.ready() {
            return;
        }
        if let Some(root) = self.f.mount.mountpoint() {
            return self.f.handoff.open_local(&root.join(item.path.trim_start_matches('/')), false);
        }
        let handoff = Rc::clone(&self.f.handoff);
        self.fetch(vec![item.clone()], move |o| {
            if let Some(path) = o.and_then(|o| o.paths.into_iter().next()) {
                handoff.open_local(&path, false);
            }
        });
    }

    pub(crate) fn live(&self) -> bool {
        self.link.get() == Link::Live
    }

    pub(crate) fn now(&self) -> i64 {
        if self.demo {
            DEMO_NOW_MS
        } else {
            policy::now_ms()
        }
    }

    pub(crate) fn sample_toast(&self) {
        self.ctx.toast("Sample data: nothing was sent to a phone");
    }

    /// This page again later, unless another phone took over in between.
    pub(crate) fn same_phone(self: &Rc<Self>) -> impl Fn() -> Option<Rc<Ops>> + 'static {
        let (weak, phone) = (Rc::downgrade(self), self.ctx.hub.for_this_phone());
        move || weak.upgrade().filter(|_| phone.is_current())
    }

    /// Whether the phone can be asked for something now; says so when it can't.
    pub(crate) fn ready(&self) -> bool {
        if self.demo {
            self.sample_toast();
            return false;
        }
        if !self.live() {
            self.ctx.toast("The phone isn't connected right now");
            return false;
        }
        true
    }

    /// What a drag carries: real paths while the phone is mounted, else files fetched once a
    /// drop target asks.
    pub(crate) fn drag_content(self: &Rc<Self>, items: Vec<FileItem>) -> Option<gdk::ContentProvider> {
        self.dragging.replace(Some(items.clone()));
        if let Some(root) = self.f.mount.mountpoint() {
            let files: Vec<gio::File> =
                items.iter().map(|i| gio::File::for_path(root.join(i.path.trim_start_matches('/')))).collect();
            return Some(gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value()));
        }
        let page = Rc::new(self.same_phone());
        Some(
            lazy::LazyFiles::new(Rc::new(move || {
                let (page, items) = (Rc::clone(&page), items.clone());
                Box::pin(async move {
                    // Asked for when the drop lands: the same path on another phone is another file.
                    let Some(p) = page() else { return Vec::new() };
                    let (tx, rx) = async_channel::bounded(1);
                    p.fetch(items, move |o| {
                        let _ = tx.try_send(o.map(|o| o.paths).unwrap_or_default());
                    });
                    drop(p);
                    rx.recv().await.unwrap_or_default()
                })
            }))
            .upcast(),
        )
    }

    /// Lets `widget` take files into the folder `dest` names. Phone files are moved (only where
    /// `own_ok`), others are uploaded. `hint` gets the line to show while something hangs over the
    /// widget ("Drop files to upload to /Download") and `None` when it left. The widget itself carries
    /// the `fl-target` class meanwhile, where `own_ok`.
    pub(crate) fn add_drop(
        self: &Rc<Self>,
        widget: &impl IsA<gtk::Widget>,
        dest: impl Fn() -> Option<String> + 'static,
        own_ok: bool,
        hint: Hint,
    ) {
        let dest = Rc::new(dest);
        // Async, so a phone file dragged onto a phone folder is never fetched just to move it.
        let t = gtk::DropTargetAsync::new(None, gdk::DragAction::COPY);
        let (weak, d) = (Rc::downgrade(self), Rc::clone(&dest));
        t.connect_accept(move |_, drop| {
            let (Some(p), Some(dest)) = (weak.upgrade(), d()) else { return false };
            let f = drop.formats();
            let files = f.contain_mime_type("text/uri-list") || f.contains_type(gdk::FileList::static_type());
            let own = p.dragging.borrow();
            files
                && match own.as_ref() {
                    Some(items) => own_ok && !moves(items, &dest).is_empty(),
                    None => p.live(),
                }
        });
        let (weak, d, show) = (Rc::downgrade(self), Rc::clone(&dest), Rc::clone(&hint));
        t.connect_drag_enter(move |t, _, _, _| {
            if let (Some(p), Some(dest)) = (weak.upgrade(), d()) {
                show(Some(&if p.dragging.borrow().is_some() {
                    format!("Drop to move into {}", folder_name(&dest))
                } else {
                    format!("Drop files to upload to {dest}")
                }));
            }
            if let Some(w) = t.widget().filter(|_| own_ok) {
                w.add_css_class("fl-target");
            }
            gdk::DragAction::COPY
        });
        let show = Rc::clone(&hint);
        t.connect_drag_leave(move |t, _| {
            if let Some(w) = t.widget() {
                w.remove_css_class("fl-target");
            }
            show(None);
        });
        let weak = Rc::downgrade(self);
        t.connect_drop(move |t, drop, _, _| {
            if let Some(w) = t.widget() {
                w.remove_css_class("fl-target");
            }
            let (Some(p), Some(dest)) = (weak.upgrade(), dest()) else { return false };
            hint(None);
            let own = p.dragging.borrow().clone();
            if let Some(items) = own {
                p.move_into(&items, &dest);
                drop.finish(gdk::DragAction::COPY);
                return true;
            }
            let (page, drop) = (p.same_phone(), drop.clone());
            glib::spawn_future_local(async move {
                let got = drop.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await;
                let list = got.ok().and_then(|v| v.get::<gdk::FileList>().ok());
                drop.finish(if list.is_some() { gdk::DragAction::COPY } else { gdk::DragAction::empty() });
                if let (Some(p), Some(list)) = (page(), list) {
                    p.upload(dest, list.files().iter().filter_map(|f| f.path()).collect());
                }
            });
            true
        });
        widget.add_controller(t);
    }

    pub(crate) fn move_into(self: &Rc<Self>, items: &[FileItem], dest: &str) {
        let list = moves(items, dest);
        if list.is_empty() || !self.ready() {
            return;
        }
        let name = folder_name(dest);
        self.rename_all(list, move |p, done| {
            if done.is_empty() {
                return;
            }
            let undo: Vec<(String, String)> = done.iter().map(|(a, b)| (b.clone(), a.clone())).collect();
            let page = p.same_phone();
            let text = format!("{} moved into {name}", items_text(undo.len()));
            p.ctx.toasts.action(&text, "Undo", 8, move || {
                if let Some(p) = page().filter(|p| p.ready()) {
                    p.rename_all(undo.clone(), |_, _| {});
                }
            });
        });
    }

    /// Renames one after another (never over an existing file); `then` gets the ones that worked.
    pub(crate) fn rename_all(self: &Rc<Self>, list: Vec<(String, String)>, then: impl FnOnce(&Rc<Ops>, Vec<(String, String)>) + 'static) {
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move {
                let (mut done, mut error) = (Vec::new(), None);
                for (from, to) in list {
                    match c.vfs_rename(from.clone(), to.clone(), false).await {
                        Ok(()) => done.push((from, to)),
                        Err(e) => {
                            error.get_or_insert(e);
                        }
                    }
                }
                Ok((done, error))
            },
            move |r| {
                let Some(p) = weak.upgrade() else { return };
                match r {
                    Ok((done, error)) => {
                        if let Some(e) = error {
                            p.ctx.toast(&message(&e));
                        }
                        then(&p, done);
                        p.tell(OpsEvent::Changed);
                    }
                    Err(e) => p.ctx.toast(&message(&e)),
                }
            },
        );
    }

    pub(crate) fn ask_new_folder(self: &Rc<Self>, dir: String) {
        let weak = Rc::downgrade(self);
        ask_name(&self.ctx, "New folder", "", "Create", move |name| {
            let Some(p) = weak.upgrade() else { return };
            let Some(name) = policy::valid_new_name(&name) else { return p.ctx.toast("A folder can't have this name") };
            if !p.ready() {
                return;
            }
            let path = policy::join_path(&dir, &name);
            p.reveal.replace(Some(path.clone()));
            p.run_change(move |c| async move { c.vfs_mkdir(path).await });
        });
    }

    pub(crate) fn run_change<F, Fut>(self: &Rc<Self>, f: F)
    where
        F: FnOnce(Arc<ConduitClient>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), ConduitError>> + Send + 'static,
    {
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(f, move |r| {
            let Some(p) = weak.upgrade() else { return };
            if let Err(e) = r {
                p.reveal.replace(None);
                p.ctx.toast(&message(&e));
            }
            p.tell(OpsEvent::Changed);
        });
    }

    pub(crate) fn ask_rename(self: &Rc<Self>, item: &FileItem) {
        if policy::is_protected_root(&item.path) {
            return self.ctx.toast("This folder can't be renamed");
        }
        let weak = Rc::downgrade(self);
        let from = item.path.clone();
        ask_name(&self.ctx, "Rename", &item.name, "Rename", move |name| {
            let Some(p) = weak.upgrade() else { return };
            let Some(name) = policy::valid_new_name(&name) else { return p.ctx.toast("A file can't have this name") };
            let to = policy::join_path(&policy::parent_path(&from), &name);
            if to == from || !p.ready() {
                return;
            }
            p.reveal.replace(Some(to.clone()));
            p.run_change(move |c| async move { c.vfs_rename(from, to, false).await });
        });
    }

    pub(crate) fn ask_delete(self: &Rc<Self>, items: Vec<FileItem>) {
        if items.is_empty() {
            return;
        }
        if items.iter().any(|i| policy::is_protected_root(&i.path)) {
            return self.ctx.toast("The phone's storage folders can't be deleted");
        }
        let (heading, body) = delete_copy(&items);
        let weak = Rc::downgrade(self);
        confirm(&self.ctx, &heading, &body, "Delete", move || {
            let Some(p) = weak.upgrade().filter(|p| p.ready()) else { return };
            p.run_change(move |c| async move {
                let mut first = Ok(());
                for i in items {
                    if let Err(e) = c.vfs_delete(i.path, i.is_dir).await {
                        if first.is_ok() {
                            first = Err(e);
                        }
                    }
                }
                first
            });
        });
    }

    /// Runs `work` as a job with progress and Cancel; `done` gets `None` when it was cancelled.
    pub(crate) fn start_job<T, Fut>(
        self: &Rc<Self>,
        title: String,
        up: bool,
        work: impl FnOnce(Arc<ConduitClient>, Arc<Mutex<Progress>>) -> Fut,
        done: impl FnOnce(&Rc<Ops>, Option<T>) + 'static,
    ) where
        T: Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let Some(client) = self.ctx.hub.client() else { return };
        let progress = Arc::new(Mutex::new(Progress::default()));
        let task = self.ctx.hub.runtime().spawn(work(client, Arc::clone(&progress)));
        let id = self.next_job.get();
        self.next_job.set(id + 1);
        let (now, handle) = (Arc::clone(&progress), task.abort_handle());
        let abort = self.f.transfers.copies.begin(up, move || lock(&now).current.clone(), move || handle.abort());
        self.jobs.borrow_mut().push(Job { id, title, up, progress, abort: abort.clone() });
        self.tell(OpsEvent::Jobs);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = task.await.ok();
            abort.ended();
            let Some(p) = weak.upgrade() else { return };
            p.jobs.borrow_mut().retain(|j| j.id != id);
            p.tell(OpsEvent::Jobs);
            done(&p, r);
        });
    }

    /// Copies phone files into Downloads/Conduit; `done` gets `None` when cancelled.
    pub(crate) fn fetch(self: &Rc<Self>, items: Vec<FileItem>, done: impl FnOnce(Option<Outcome>) + 'static) {
        let set = Arc::clone(&self.reserved);
        let title = title_of(items.len(), items.first().map(|i| i.name.as_str()));
        self.start_job(title, false, move |c, pr| async move { run_download(c, items, downloads_root(), set, pr).await }, move |p, o: Option<Outcome>| {
            if let Some(e) = o.as_ref().filter(|o| o.failed > 0) {
                p.ctx.toast(&e.text("downloaded"));
            }
            done(o);
        });
    }

    pub(crate) fn download(self: &Rc<Self>, items: Vec<FileItem>) {
        if items.is_empty() || !self.ready() {
            return;
        }
        let ctx = self.ctx.clone();
        self.fetch(items, move |o| {
            let Some(o) = o.filter(|o| o.failed == 0) else { return };
            let ctx2 = ctx.clone();
            ctx.toasts.action(&format!("{} to Downloads/Conduit", o.text("downloaded")), "Show", 6, move || {
                let Some(path) = o.paths.first() else { return };
                let c = ctx2.clone();
                gtk::FileLauncher::new(Some(&gio::File::for_path(path))).open_containing_folder(
                    ctx2.window().as_ref(),
                    None::<&gio::Cancellable>,
                    move |r| {
                        if r.is_err() {
                            c.toast("No file manager answered; the file is in Downloads/Conduit");
                        }
                    },
                );
            });
        });
    }

    pub(crate) fn save_as(self: &Rc<Self>, item: &FileItem) {
        if item.is_dir || !self.ready() {
            return;
        }
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Save from phone");
        dialog.set_initial_name(Some(&policy::sanitize_name(&item.name, "Download")));
        // No home folder: no starting folder either; the dialog picks its own.
        if let Ok(downloads) = conduit_platform::paths::downloads_dir() {
            let start = if downloads.is_dir() { downloads } else { downloads.parent().map(PathBuf::from).unwrap_or(downloads) };
            dialog.set_initial_folder(Some(&gio::File::for_path(start)));
        }
        let window = self.ctx.window();
        let (remote, name) = (item.path.clone(), item.name.clone());
        let page = self.same_phone();
        glib::spawn_future_local(async move {
            let Ok(file) = dialog.save_future(window.as_ref()).await else { return };
            let Some(local) = file.path() else { return };
            let Some(p) = page().filter(|p| p.ready()) else { return };
            let current = name.clone();
            p.start_job(
                name,
                false,
                move |c, pr| async move {
                    *lock(&pr) = Progress { total: 1, current: current.clone(), ..Progress::default() };
                    let local = local.to_string_lossy().into_owned();
                    let copy = |_| c.vfs_download_file(remote.clone(), local.clone());
                    patience(&c, &pr).copy(TransferDirection::ToMac, &current, copy).await
                },
                |p, r| match r {
                    Some(Ok(_)) => p.ctx.toast("Saved"),
                    Some(Err(e)) => p.ctx.toast(&format!("Not saved: {}", message(&e))),
                    None => p.ctx.toast("Cancelled"),
                },
            );
        });
    }

    pub(crate) fn open_mount(&self) {
        if self.demo {
            return self.sample_toast();
        }
        let Some(at) = self.f.mount.mountpoint() else { return };
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&at)));
        let ctx = self.ctx.clone();
        launcher.launch(self.ctx.window().as_ref(), None::<&gio::Cancellable>, move |r| {
            if r.is_err() {
                ctx.toast("No file manager answered; open the mount folder yourself");
            }
        });
    }

    pub(crate) fn choose_upload(self: &Rc<Self>, dir: String, folders: bool) {
        if !self.ready() {
            return;
        }
        let dialog = gtk::FileDialog::new();
        dialog.set_title(&format!("Upload to {}", folder_name(&dir)));
        dialog.set_accept_label(Some("Upload"));
        let window = self.ctx.window();
        let page = self.same_phone();
        glib::spawn_future_local(async move {
            let picked = if folders {
                dialog.select_multiple_folders_future(window.as_ref()).await
            } else {
                dialog.open_multiple_future(window.as_ref()).await
            };
            if let (Ok(model), Some(p)) = (picked, page()) {
                p.upload(dir, files_of(&model));
            }
        });
    }

    /// Copies files and folders into `dir` on the phone. Names already there are asked about
    /// once, before anything is sent; one failure does not stop the rest.
    pub(crate) fn upload(self: &Rc<Self>, dir: String, paths: Vec<PathBuf>) {
        if paths.is_empty() || !self.ready() {
            return;
        }
        let (page, ctx, d) = (self.same_phone(), self.ctx.clone(), dir.clone());
        self.ctx.hub.call(
            move |c| async move {
                let list = sources(paths).await;
                let taken = names_in(&c, &d).await?;
                Ok((list, taken))
            },
            move |r: Result<(Vec<Source>, HashSet<String>), ConduitError>| {
                let Some(p) = page() else { return ctx.toast(SWITCHED) };
                let (list, taken) = match r {
                    Ok(v) => v,
                    Err(e) => return p.ctx.toast(&message(&e)),
                };
                if list.is_empty() {
                    return p.ctx.toast("These can't be read as files on this computer");
                }
                let clashes: Vec<String> =
                    list.iter().filter(|s| taken.contains(&s.name.to_lowercase())).map(|s| s.name.clone()).collect();
                if clashes.is_empty() {
                    return p.send(dir, list, taken, OnConflict::Skip);
                }
                let weak = Rc::downgrade(&p);
                ask_conflict(&p.ctx, &clashes, &folder_name(&dir), move |on| {
                    if let Some(p) = weak.upgrade().filter(|p| p.ready()) {
                        p.send(dir, list, taken, on);
                    }
                });
            },
        );
    }

    pub(crate) fn send(self: &Rc<Self>, dir: String, list: Vec<Source>, taken: HashSet<String>, on: OnConflict) {
        let title = title_of(list.len(), list.first().map(|s| s.name.as_str()));
        self.start_job(title, true, move |c, pr| run_upload(c, dir, list, taken, on, pr), |p, o: Option<Outcome>| {
            p.ctx.toast(&o.map_or_else(|| "Upload cancelled".to_owned(), |o| o.text("uploaded")));
            if p.live() {
                p.tell(OpsEvent::Changed);
            }
        });
    }
}

/// Asks once what to do with names that are already there.
pub(crate) fn ask_conflict(ctx: &Ctx, names: &[String], folder: &str, done: impl FnOnce(OnConflict) + 'static) {
    let (heading, body) = match names {
        [one] => (format!("\"{one}\" is already there"), format!("{folder} on the phone has something with this name.")),
        many => (
            format!("{} are already there", items_text(many.len())),
            format!("{folder} on the phone has things named {}.", many.iter().take(3).map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ")),
        ),
    };
    let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));
    dialog.add_responses(&[("cancel", "Cancel"), ("skip", "Skip"), ("replace", "Replace"), ("both", "Keep both")]);
    dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
    dialog.set_response_appearance("both", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("both"));
    dialog.set_close_response("cancel");
    one_phone(ctx, &dialog);
    let window = ctx.window();
    ctx.hub.for_this_phone().when(async move { dialog.choose_future(window.as_ref()).await }, move |answer| {
        let on = match answer.as_str() {
            "skip" => OnConflict::Skip,
            "replace" => OnConflict::Replace,
            "both" => OnConflict::KeepBoth,
            _ => return,
        };
        done(on);
    });
}

/// A name prompt; `done` gets the typed text on confirm. The part before the extension is
/// selected, so typing renames without losing it.
pub(crate) fn ask_name(ctx: &Ctx, heading: &str, initial: &str, verb: &str, done: impl FnOnce(String) + 'static) {
    let dialog = adw::AlertDialog::new(Some(heading), None);
    let entry = gtk::Entry::new();
    entry.set_text(initial);
    if initial.is_empty() {
        entry.set_placeholder_text(Some("Folder name"));
    }
    entry.set_activates_default(true);
    dialog.set_extra_child(Some(&entry));
    dialog.add_responses(&[("cancel", "Cancel"), ("ok", verb)]);
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("ok"));
    dialog.set_close_response("cancel");
    one_phone(ctx, &dialog);
    dialog.set_response_enabled("ok", policy::valid_new_name(initial).is_some());
    let d = dialog.downgrade();
    entry.connect_changed(move |e| {
        if let Some(d) = d.upgrade() {
            d.set_response_enabled("ok", policy::valid_new_name(&e.text()).is_some());
        }
    });
    let stem = split_name(initial).0.chars().count() as i32;
    dialog.set_focus(Some(&entry));
    // The dialog gives the field the focus when it is ready, and that selects everything.
    let (e, first) = (entry.downgrade(), initial.to_owned());
    let focus = gtk::EventControllerFocus::new();
    focus.connect_enter(move |_| {
        let (e, first) = (e.clone(), first.clone());
        glib::idle_add_local_once(move || {
            if let Some(e) = e.upgrade().filter(|e| e.text() == first) {
                e.select_region(0, stem);
            }
        });
    });
    entry.add_controller(focus);
    let window = ctx.window();
    ctx.hub.for_this_phone().when(async move { dialog.choose_future(window.as_ref()).await }, move |answer| {
        if answer == "ok" {
            done(entry.text().to_string());
        }
    });
}

pub(crate) fn popup(menu: &gio::Menu, on: &gtk::Widget, x: f64, y: f64) {
    let pop = gtk::PopoverMenu::from_model(Some(menu));
    pop.set_halign(gtk::Align::Start);
    open_on(pop.upcast_ref(), on, Some((x, y)));
}

/// Gives `pop` its place at `on`, or at a point of it. Screen readers are told nothing of what is inside a button: the
/// menu hangs on what holds it.
pub(crate) fn hang(pop: &gtk::Popover, on: &gtk::Widget, at: Option<(f64, f64)>) {
    let holder = on.parent().filter(|_| on.is::<gtk::Button>()).unwrap_or_else(|| on.clone());
    let b = on.compute_bounds(&holder).unwrap_or_else(gtk::graphene::Rect::zero);
    let (x, y, w, h) = match at {
        Some((x, y)) => (b.x() + x as f32, b.y() + y as f32, 1.0, 1.0),
        None => (b.x(), b.y(), b.width(), b.height()),
    };
    // Something wide in it would else make the holder wide as well, and what stands there would move.
    pop.set_hexpand(false);
    pop.set_vexpand(false);
    pop.set_parent(&holder);
    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, w as i32, h as i32)));
}

/// Opens `pop` at `on`, or at a point of it, and lets go of it once it closed.
pub(crate) fn open_on(pop: &gtk::Popover, on: &gtk::Widget, at: Option<(f64, f64)>) {
    hang(pop, on, at);
    pop.set_has_arrow(false);
    let on = on.downgrade();
    pop.connect_closed(move |pop| {
        // Not to the holder's first button. The chosen action comes after this and may move it on.
        if let Some(on) = on.upgrade().filter(|on| on.is::<gtk::Button>()) {
            on.grab_focus();
        }
        // After that action ran: it is looked up through the popover's parent.
        let pop = pop.clone();
        glib::idle_add_local_once(move || pop.unparent());
    });
    pop.popup();
}
