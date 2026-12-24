//! Quick Look: one file, large. Floats over Files (space bar) and fills Photos (the viewer).
//!
//! What is known shows at once (the thumbnail, the facts); the real picture or text follows when it
//! was read. Nothing is written to disk.

use super::cell::look_of;
use crate::design::mac::{button, ic, icon, icon_button, small, strong, tinted, Icon, Kind, Tint};
use crate::design::widgets::text;
use crate::features::policy;
use crate::ui::phonefs::preview::{kind_text, preview_kind, read_preview, Preview, PreviewKind};
use crate::ui::phonefs::thumbs::{sample_picture, ThumbKey, ThumbSlot, THUMB_TILE_PX};
use crate::ui::phonefs::{format_date, place_trail, Ops};
use conduit_ffi::FileItem;
use gtk::{gdk, glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Pictures kept, so going back is instant.
const KEEP: usize = 3;

type Step = Rc<dyn Fn(i32) -> Option<FileItem>>;

pub struct Look {
    pub root: gtk::Overlay,
    ops: Rc<Ops>,
    /// Fills the page; its owner's toolbar has the name and the buttons.
    full: bool,
    title: gtk::Label,
    facts: gtk::Label,
    stack: gtk::Stack,
    picture: gtk::Picture,
    play: gtk::Button,
    words: gtk::Label,
    more: gtk::Label,
    big: Icon,
    big_thumb: gtk::Picture,
    big_name: gtk::Label,
    big_facts: gtk::Label,
    note: gtk::Label,
    spinner: gtk::Spinner,
    prev: gtk::Button,
    next: gtk::Button,
    item: RefCell<Option<FileItem>>,
    key: RefCell<Option<ThumbKey>>,
    /// The real thing is on screen: a late thumbnail must not replace it.
    sharp: Cell<bool>,
    kept: RefCell<Vec<(ThumbKey, gdk::Texture)>>,
    gen: Cell<u64>,
    task: RefCell<Option<tokio::task::AbortHandle>>,
    step: RefCell<Option<Step>>,
    closed: RefCell<Option<Rc<dyn Fn()>>>,
}

impl ThumbSlot for Look {
    fn key(&self) -> Option<ThumbKey> {
        self.key.borrow().clone()
    }

    fn set_thumb(&self, t: Option<&gdk::Texture>) {
        if self.sharp.get() {
            return;
        }
        self.picture.set_paintable(t);
        self.big_thumb.set_paintable(t);
        self.big_thumb.set_visible(t.is_some());
        self.big.set_visible(t.is_none());
    }
}

/// `JPG image, 3.4 MB, 18 Dec, 20:12, DCIM › Camera`.
pub fn facts_of(i: &FileItem, now: i64) -> String {
    let mut v = vec![kind_text(i)];
    if !i.is_dir {
        v.push(policy::format_bytes(i.size));
    }
    v.push(format_date(i.mtime_ms, now));
    v.push(place_trail(&policy::parent_path(&i.path)));
    v.retain(|s| !s.is_empty());
    v.join(" · ")
}

fn arrow(path: &'static str, name: &str, side: gtk::Align) -> gtk::Button {
    let b = icon_button(path, name);
    b.remove_css_class("small");
    b.add_css_class("mac-glass");
    b.add_css_class("mf-arrow");
    b.set_halign(side);
    b.set_valign(gtk::Align::Center);
    b
}

impl Look {
    pub fn new(ops: &Rc<Ops>, full: bool) -> Rc<Look> {
        let root = gtk::Overlay::new();
        root.add_css_class(if full { "mf-viewer" } else { "mf-look" });
        root.set_overflow(gtk::Overflow::Hidden);
        root.set_visible(false);
        root.set_focusable(true);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_child(Some(&col));

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.add_css_class("mf-look-head");
        let close = icon_button(ic::CLOSE, "Close (Space)");
        let names = gtk::Box::new(gtk::Orientation::Vertical, 0);
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        let title = strong("");
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let facts = text("", &["mac-tiny"]);
        facts.set_ellipsize(gtk::pango::EllipsizeMode::End);
        names.append(&title);
        names.append(&facts);
        let save = button("Save", Some(ic::DOWNLOAD), Kind::Normal);
        let open = button("Open", None, Kind::Normal);
        head.append(&close);
        head.append(&names);
        head.append(&save);
        head.append(&open);
        head.set_visible(!full);
        col.append(&head);

        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_can_shrink(true);
        let play = gtk::Button::new();
        play.add_css_class("mf-play-big");
        play.set_child(Some(&icon(ic::PLAY, 24).weight(2.0).filled()));
        play.set_halign(gtk::Align::Center);
        play.set_valign(gtk::Align::Center);
        crate::design::widgets::set_accessible_label(&play, "Play in your video app", true);
        let shot = gtk::Overlay::new();
        shot.set_child(Some(&picture));
        shot.add_overlay(&play);
        stack.add_named(&shot, Some("picture"));

        let words = text("", &["mac-mono", "mf-words"]);
        words.set_yalign(0.0);
        words.set_selectable(true);
        words.set_wrap(true);
        words.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        let more = small("Only the start is shown here. Open the file to read all of it.");
        more.add_css_class("mf-words-more");
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.append(&words);
        page.append(&more);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_child(Some(&page));
        stack.add_named(&scroll, Some("text"));

        let plain = gtk::Box::new(gtk::Orientation::Horizontal, 22);
        plain.set_halign(gtk::Align::Center);
        plain.set_valign(gtk::Align::Center);
        plain.add_css_class("mf-plain");
        let art = gtk::Overlay::new();
        let base = gtk::Box::new(gtk::Orientation::Vertical, 0);
        base.set_size_request(112, 112);
        art.set_child(Some(&base));
        let big = tinted(ic::DOC, 92, Tint::Muted).weight(0.9);
        let big_thumb = gtk::Picture::new();
        big_thumb.set_can_shrink(true);
        art.add_overlay(&big);
        art.add_overlay(&big_thumb);
        art.set_valign(gtk::Align::Center);
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 4);
        lines.set_valign(gtk::Align::Center);
        let big_name = text("", &["mac-name"]);
        big_name.set_wrap(true);
        big_name.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        big_name.set_lines(3);
        big_name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        big_name.set_max_width_chars(24);
        let big_facts = small("");
        big_facts.set_wrap(true);
        big_facts.set_max_width_chars(40);
        lines.append(&big_name);
        lines.append(&big_facts);
        plain.append(&art);
        plain.append(&lines);
        stack.add_named(&plain, Some("facts"));
        col.append(&stack);

        let note = small("");
        note.add_css_class("mac-glass");
        note.add_css_class("mf-note");
        note.set_halign(gtk::Align::Center);
        note.set_valign(gtk::Align::End);
        note.set_visible(false);
        root.add_overlay(&note);
        let spinner = gtk::Spinner::new();
        spinner.add_css_class("mac-spin");
        spinner.set_halign(gtk::Align::End);
        spinner.set_valign(gtk::Align::End);
        spinner.set_margin_end(16);
        spinner.set_margin_bottom(16);
        spinner.set_can_target(false);
        root.add_overlay(&spinner);
        let prev = arrow(ic::BACK, "Previous", gtk::Align::Start);
        let next = arrow(ic::FORWARD, "Next", gtk::Align::End);
        prev.set_visible(full);
        next.set_visible(full);
        root.add_overlay(&prev);
        root.add_overlay(&next);

        let look = Rc::new(Look {
            root,
            ops: Rc::clone(ops),
            full,
            title,
            facts,
            stack,
            picture,
            play: play.clone(),
            words,
            more,
            big,
            big_thumb,
            big_name,
            big_facts,
            note,
            spinner,
            prev: prev.clone(),
            next: next.clone(),
            item: RefCell::new(None),
            key: RefCell::new(None),
            sharp: Cell::new(false),
            kept: RefCell::default(),
            gen: Cell::new(0),
            task: RefCell::new(None),
            step: RefCell::new(None),
            closed: RefCell::new(None),
        });
        let on = |b: &gtk::Button, f: fn(&Rc<Look>)| {
            let weak = Rc::downgrade(&look);
            b.connect_clicked(move |_| {
                if let Some(l) = weak.upgrade() {
                    f(&l);
                }
            });
        };
        on(&close, |l| l.close());
        on(&prev, |l| l.go(-1));
        on(&next, |l| l.go(1));
        for b in [&open, &play] {
            on(b, |l| {
                if let Some(i) = l.item() {
                    l.ops.open_file(&i);
                }
            });
        }
        on(&save, |l| {
            if let Some(i) = l.item() {
                l.ops.download(vec![i]);
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&look);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(l) = weak.upgrade().filter(|_| (state & gtk::accelerator_get_default_mod_mask()).is_empty()) else {
                return glib::Propagation::Proceed;
            };
            match key {
                gdk::Key::space | gdk::Key::Escape => l.close(),
                gdk::Key::Left | gdk::Key::Up => l.go(-1),
                gdk::Key::Right | gdk::Key::Down => l.go(1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        look.root.add_controller(keys);
        look
    }

    /// `f(-1)` and `f(1)` move the owner's selection and give the file that is chosen then.
    pub fn connect_step(&self, f: impl Fn(i32) -> Option<FileItem> + 'static) {
        self.step.replace(Some(Rc::new(f)));
    }

    pub fn connect_closed(&self, f: impl Fn() + 'static) {
        self.closed.replace(Some(Rc::new(f)));
    }

    pub fn is_open(&self) -> bool {
        self.root.is_visible()
    }

    /// The file on show.
    pub fn item(&self) -> Option<FileItem> {
        self.item.borrow().clone()
    }

    pub fn close(&self) {
        if !self.root.is_visible() {
            return;
        }
        self.stop();
        self.root.set_visible(false);
        self.item.replace(None);
        self.key.replace(None);
        self.picture.set_paintable(gdk::Paintable::NONE);
        self.big_thumb.set_paintable(gdk::Paintable::NONE);
        self.words.set_text("");
        let f = self.closed.borrow().clone();
        if let Some(f) = f {
            f();
        }
    }

    /// Another phone is the active one: nothing of the old one stays, on screen or in memory.
    pub fn forget(&self) {
        self.close();
        self.kept.borrow_mut().clear();
    }

    fn stop(&self) {
        self.gen.set(self.gen.get() + 1);
        if let Some(t) = self.task.take() {
            t.abort();
        }
        self.spinner.set_spinning(false);
    }

    fn go(self: &Rc<Self>, by: i32) {
        let step = self.step.borrow().clone();
        if let Some(i) = step.and_then(|f| f(by)) {
            self.show(&i);
        }
    }

    /// Whether there is a file on either side.
    pub fn set_ends(&self, prev: bool, next: bool) {
        self.prev.set_sensitive(prev);
        self.next.set_sensitive(next);
    }

    pub fn show(self: &Rc<Self>, item: &FileItem) {
        self.stop();
        if let Some(k) = self.key.take() {
            self.ops.thumbs.drop_wish(&k, self);
        }
        let now = self.ops.now();
        let facts = facts_of(item, now);
        self.title.set_text(&item.name);
        self.facts.set_text(&facts);
        self.big_name.set_text(&item.name);
        self.big_facts.set_text(&facts.replace(" · ", "\n"));
        let (path, tint) = look_of(item);
        self.big.set_path(path);
        self.big.set_tint(tint);
        self.note.set_visible(false);
        self.sharp.set(false);
        self.set_thumb(None);
        self.item.replace(Some(item.clone()));
        let key = ThumbKey::of(item, THUMB_TILE_PX);
        self.key.replace(key.clone());
        let video = item.mime.starts_with("video/");
        let kind = preview_kind(item);
        // The viewer shows pictures only: without the real one its thumbnail has to do.
        let view = match kind {
            PreviewKind::Text => "text",
            PreviewKind::Picture => "picture",
            PreviewKind::Facts if key.is_some() => "picture",
            PreviewKind::Facts => "facts",
        };
        self.play.set_visible(video);
        self.words.set_text("");
        self.more.set_visible(false);
        self.stack.set_visible_child_name(view);
        // The card itself says it all, larger.
        self.title.set_visible(view != "facts");
        self.facts.set_visible(view != "facts");
        self.fit(view);
        self.root.set_visible(true);
        self.root.update_property(&[gtk::accessible::Property::Label(&item.name)]);
        self.root.grab_focus();
        if let Some(k) = key.clone() {
            self.ops.thumbs.want(k, self);
        }
        if kind == PreviewKind::Facts {
            if key.is_some() && !video {
                self.say("Too large to show in full here. Open it to see every detail.");
            }
            return;
        }
        if let Some(t) = key.as_ref().and_then(|k| self.held(k)) {
            return self.sharpen(&t);
        }
        if self.ops.demo {
            return self.sample(item, kind);
        }
        self.read(item.clone(), key);
    }

    fn read(self: &Rc<Self>, item: FileItem, key: Option<ThumbKey>) {
        let Some(client) = self.ops.ctx.hub.client().filter(|_| self.ops.live()) else {
            return self.say("Shown in full once the phone is connected again.");
        };
        self.spinner.set_spinning(true);
        let gen = self.gen.get();
        let task = self.ops.ctx.hub.runtime().spawn(read_preview(client, item));
        self.task.replace(Some(task.abort_handle()));
        let (weak, phone): (Weak<Look>, _) = (Rc::downgrade(self), self.ops.ctx.hub.for_this_phone());
        glib::spawn_future_local(async move {
            let got = task.await;
            let Some(l) = weak.upgrade().filter(|l| l.gen.get() == gen && phone.is_current()) else { return };
            l.spinner.set_spinning(false);
            match got {
                Ok(Ok(Preview::Picture(t))) => {
                    if let Some(k) = key {
                        l.keep(k, &t);
                    }
                    l.sharpen(&t);
                }
                Ok(Ok(Preview::Text(s, more))) => {
                    l.words.set_text(&s);
                    l.more.set_visible(more);
                }
                Ok(Err(why)) => l.say(&why),
                Err(_) => {}
            }
        });
    }

    /// Sample files (`CONDUIT_DEMO=1`) have sample contents.
    fn sample(self: &Rc<Self>, item: &FileItem, kind: PreviewKind) {
        if kind == PreviewKind::Text {
            self.words.set_text("Sample text file\n\nThe start of a text file is shown here, so there is no need to open it.\n");
        } else {
            self.sharpen(&sample_picture(&item.path, 960, 720));
        }
    }

    fn sharpen(&self, t: &gdk::Texture) {
        self.sharp.set(true);
        self.picture.set_paintable(Some(t));
    }

    fn say(&self, s: &str) {
        self.note.set_text(s);
        self.note.set_visible(true);
    }

    fn held(&self, k: &ThumbKey) -> Option<gdk::Texture> {
        self.kept.borrow().iter().find(|(h, _)| h == k).map(|(_, t)| t.clone())
    }

    fn keep(&self, k: ThumbKey, t: &gdk::Texture) {
        let mut v = self.kept.borrow_mut();
        v.retain(|(h, _)| *h != k);
        v.push((k, t.clone()));
        if v.len() > KEEP {
            v.remove(0);
        }
    }

    /// Pictures and text take most of the page, facts a small card.
    fn fit(&self, view: &str) {
        if self.full {
            return;
        }
        let plain = view == "facts";
        let align = if plain { gtk::Align::Center } else { gtk::Align::Fill };
        self.root.set_halign(align);
        self.root.set_valign(align);
        let m = if plain { 0 } else { 28 };
        for f in [gtk::Widget::set_margin_top, gtk::Widget::set_margin_bottom, gtk::Widget::set_margin_start, gtk::Widget::set_margin_end] {
            f(self.root.upcast_ref(), m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_leave_out_what_is_unknown() {
        let mut i = FileItem {
            path: "/DCIM/Camera/a.jpg".into(), name: "a.jpg".into(), is_dir: false, size: 2_000_000, mtime_ms: 0, mime: "image/jpeg".into(),
        };
        assert!(facts_of(&i, 1).starts_with("JPG image · 2"));
        assert!(facts_of(&i, 1).ends_with("DCIM › Camera"));
        i.is_dir = true;
        assert!(facts_of(&i, 1).starts_with("Folder · DCIM"));
    }
}
