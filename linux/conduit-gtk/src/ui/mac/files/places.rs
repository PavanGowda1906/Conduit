//! The column beside the listing: the usual folders, files by type, how full the phone is, and the
//! way into the computer's own file manager. In a narrow page it opens from the toolbar.

use crate::design::mac::{ic, icon_button, link, small, tinted, Bar, Fill, Tint};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::mount::MountStatus;
use crate::features::policy;
use crate::ui::phonefs::ops::{Hint, Ops};
use crate::ui::phonefs::overview::Overview;
use crate::ui::phonefs::{group_digits, tilde, Place, BREAKDOWN, KINDS, PLACES, WHATSAPP};
use gtk::prelude::*;
use std::rc::Rc;

const EJECT: &str = "M12 5l7 8H5zM5 18h14";

struct Entry {
    place: Place,
    /// Into [`PLACES`]: hidden when the phone has no such folder.
    folder: Option<usize>,
    /// Into [`KINDS`]: its count.
    kind: Option<usize>,
    button: gtk::Button,
    count: gtk::Label,
}

pub struct Places {
    pub root: gtk::ScrolledWindow,
    ops: Rc<Ops>,
    ov: Rc<Overview>,
    entries: Vec<Entry>,
    storage: gtk::Box,
    free: gtk::Label,
    bar: Bar,
    used: gtk::Label,
    mount_line: gtk::Label,
    mount: gtk::Button,
    open: gtk::Button,
    eject: gtk::Button,
}

fn icon_of(place: usize) -> &'static str {
    [ic::CAMERA, ic::DOWNLOAD, ic::DOC, ic::PHOTO, ic::MUSIC, ic::FILM].get(place).copied().unwrap_or(ic::FOLDER)
}

fn icon_of_kind(kind: usize) -> &'static str {
    match kind {
        0 => ic::CLOCK,
        1 => ic::PHOTO,
        2 => ic::FILM,
        3 => ic::MUSIC,
        WHATSAPP => ic::CHAT,
        6 => ic::DOWNLOAD,
        _ => ic::DOC,
    }
}

impl Places {
    /// `go` opens a place; `hint` names what a drop on a folder does.
    pub fn new(ops: &Rc<Ops>, ov: &Rc<Overview>, go: impl Fn(Place) + 'static, hint: Hint) -> Rc<Places> {
        let go: Rc<dyn Fn(Place)> = Rc::new(go);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.add_css_class("mf-places");
        let mut entries = Vec::new();
        let mut add = |label: &str, path: &'static str, place: Place, folder: Option<usize>, kind: Option<usize>| {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
            row.append(&tinted(path, 17, Tint::Files).weight(1.8));
            let l = text(label, &[]);
            l.set_hexpand(true);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            row.append(&l);
            let count = text("", &["mac-tiny", "mac-tnum"]);
            row.append(&count);
            let button = gtk::Button::builder().child(&row).build();
            button.add_css_class("mac-nav");
            button.add_css_class("mf-place");
            set_accessible_label(&button, label, false);
            let (go, to) = (Rc::clone(&go), place.clone());
            button.connect_clicked(move |_| go(to.clone()));
            if let Place::Folder(dir) = &place {
                let dir = dir.clone();
                ops.add_drop(&button, move || Some(dir.clone()), true, Rc::clone(&hint));
            }
            col.append(&button);
            entries.push(Entry { place, folder, kind, button, count });
        };
        add("All files", ic::PHONE, Place::root(), None, None);
        add("Recent", ic::CLOCK, Place::Kind(0), None, None);
        for (i, (_, label, path)) in PLACES.iter().enumerate() {
            add(label, icon_of(i), Place::Folder((*path).to_owned()), Some(i), None);
        }
        let head = text("By type", &["mac-side-head"]);
        head.set_accessible_role(gtk::AccessibleRole::Heading);
        for k in BREAKDOWN.into_iter().chain([WHATSAPP]) {
            add(KINDS[k].label, icon_of_kind(k), Place::Kind(k), None, Some(k));
        }
        if let Some(first) = entries.iter().find(|e| e.kind.is_some()) {
            col.insert_child_after(&head, first.button.prev_sibling().as_ref());
        }

        let fill = gtk::Box::new(gtk::Orientation::Vertical, 0);
        fill.set_vexpand(true);
        fill.set_size_request(-1, 14);
        col.append(&fill);

        // How full the phone is.
        let storage = gtk::Box::new(gtk::Orientation::Vertical, 6);
        storage.add_css_class("mf-foot");
        let free = text("", &["mac-tnum", "mf-free"]);
        let bar = Bar::new();
        let used = text("", &["mac-tiny", "mac-tnum"]);
        used.set_wrap(true);
        storage.append(&free);
        storage.append(&bar);
        storage.append(&used);
        storage.set_visible(false);
        col.append(&storage);

        // The phone as a folder of this computer.
        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 3);
        box_.add_css_class("mf-foot");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let title = text("In your file manager", &["mf-free"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_hexpand(true);
        let eject = icon_button(EJECT, "Unmount the phone");
        eject.add_css_class("mf-mini");
        top.append(&title);
        top.append(&eject);
        let mount_line = small("");
        mount_line.add_css_class("mac-tiny");
        mount_line.set_wrap(true);
        mount_line.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        let mount = link("Mount");
        let open = link("Open folder");
        for b in [&mount, &open] {
            b.set_halign(gtk::Align::Start);
        }
        box_.append(&top);
        box_.append(&mount_line);
        box_.append(&mount);
        box_.append(&open);
        col.append(&box_);

        let root = gtk::ScrolledWindow::new();
        root.set_hscrollbar_policy(gtk::PolicyType::Never);
        root.set_child(Some(&col));
        let p = Rc::new(Places {
            root,
            ops: Rc::clone(ops),
            ov: Rc::clone(ov),
            entries,
            storage,
            free,
            bar,
            used,
            mount_line,
            mount: mount.clone(),
            open: open.clone(),
            eject: eject.clone(),
        });
        for b in [&mount, &eject] {
            let weak = Rc::downgrade(&p);
            b.connect_clicked(move |_| {
                let Some(p) = weak.upgrade() else { return };
                if p.ops.demo {
                    return p.ops.sample_toast();
                }
                match p.ops.f.mount.status() {
                    MountStatus::Unmounted => p.ops.f.mount.mount(),
                    MountStatus::Mounted(_) => p.ops.f.mount.unmount_by_user(),
                    _ => {}
                }
            });
        }
        let weak = Rc::downgrade(&p);
        open.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.ops.open_mount();
            }
        });
        let weak = Rc::downgrade(&p);
        ov.connect(move || {
            if let Some(p) = weak.upgrade() {
                p.render();
            }
        });
        let weak = Rc::downgrade(&p);
        ops.f.mount.changed.add(move || {
            if let Some(p) = weak.upgrade() {
                p.render();
            }
        });
        p.render();
        p
    }

    /// Marks the row of the place on screen.
    pub fn select(&self, place: &Place) {
        for e in &self.entries {
            if e.place == *place {
                e.button.add_css_class("on");
                e.button.update_state(&[gtk::accessible::State::Selected(Some(true))]);
            } else {
                e.button.remove_css_class("on");
                e.button.update_state(&[gtk::accessible::State::Selected(Some(false))]);
            }
        }
    }

    pub fn render(&self) {
        let counts = self.ov.counts.get();
        for e in &self.entries {
            if let Some(i) = e.folder {
                e.button.set_visible(self.ov.places.borrow()[i] != Some(None));
            }
            if let Some(k) = e.kind {
                e.count.set_text(&counts[k].map(|n| group_digits(n as usize)).unwrap_or_default());
                // WhatsApp media only exists on some phones.
                e.button.set_visible(k != WHATSAPP || counts[k].is_some_and(|n| n > 0));
            }
        }
        let storage = self.ov.storage.borrow();
        self.storage.set_visible(storage.as_ref().is_some_and(|s| s.total_bytes > 0));
        if let Some(s) = storage.as_ref().filter(|s| s.total_bytes > 0) {
            self.free.set_text(&format!("{} free", policy::format_bytes(s.free_bytes)));
            self.used.set_text(&format!("{} of {} used", policy::format_bytes(s.used_bytes), policy::format_bytes(s.total_bytes)));
            self.bar.set(&[(s.used_bytes as f64 / s.total_bytes as f64, Fill::Blue)]);
        }
        self.render_mount();
    }

    fn render_mount(&self) {
        let live = self.ops.live();
        let fuse_missing = self.ops.ctx.state.with(|d| d.caps.as_ref().is_some_and(|c| !c.fuse));
        let (status, at, error) = if self.ops.demo {
            (MountStatus::Mounted("~/Phone".into()), Some("~/Phone".to_owned()), None)
        } else {
            let m = &self.ops.f.mount;
            let home = std::env::var("HOME").ok();
            (m.status(), m.mountpoint().map(|p| tilde(&p.to_string_lossy(), home.as_deref())), m.error())
        };
        let mounted = at.is_some();
        self.mount.set_visible(matches!(status, MountStatus::Unmounted) && live && !fuse_missing);
        self.open.set_visible(mounted);
        self.eject.set_visible(matches!(status, MountStatus::Mounted(_)));
        self.mount_line.set_text(&match (error, at, fuse_missing, live) {
            (Some(e), _, _, _) => format!("Mount failed: {e}"),
            (None, Some(at), _, _) => at,
            (None, None, true, _) => "FUSE isn't available: install the fuse3 package to mount the phone.".to_owned(),
            (None, None, false, _) if matches!(status, MountStatus::Mounting) => "Mounting…".to_owned(),
            (None, None, false, _) if matches!(status, MountStatus::Unmounting) => "Unmounting…".to_owned(),
            (None, None, false, true) => "Use the phone's files from any app on this computer.".to_owned(),
            (None, None, false, false) => "Mounting needs a connected phone.".to_owned(),
        });
    }
}
