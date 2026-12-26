//! Clipboard: what is on this computer's clipboard and on the phone's, sending either way, Auto-Sync,
//! and what passed between the two lately.
//!
//! Everything is [`ClipboardSync`]'s. Its history lives in memory only, for an hour, and goes when
//! the screen locks, another phone takes over or Conduit quits. Codes and what looks like a password
//! or a key are masked here ([`Clip::preview`]); they can still be copied and sent.

use super::offline::Offline;
use crate::design::mac::{
    button, card, ic, icon, icon_button, primary, section, set_button, small, switch, tinted, Columns, Kind, List,
    Page, Row, Section as Part, Tint,
};
use crate::design::widgets::set_accessible_label;
use crate::features::clipboard::{ClipboardSync, Here, Payload};
use crate::features::clips::{Clip, ClipKind, Side};
use crate::features::{self, policy};
use crate::state::Changes;
use crate::ui::alerts::{Link, LinkWatch};
use crate::ui::{home, Ctx};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Height of a picture on a card.
const PICTURE_H: i32 = 150;

/// One of the two clipboards.
struct Board {
    root: gtk::Box,
    line: gtk::Label,
    text: gtk::Label,
    picture: gtk::Picture,
    frame: adw::Clamp,
    main: gtk::Button,
    copy: gtk::Button,
    /// The clip shown, so a picture is decoded once.
    shown: Cell<Option<u64>>,
}

impl Board {
    fn new(path: &'static str, tint: Tint, name: &str, main: gtk::Button, copy: gtk::Button) -> Board {
        let root = card();
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&tinted(path, 17, tint).weight(1.9));
        let l = gtk::Label::builder().label(name).ellipsize(gtk::pango::EllipsizeMode::End).accessible_role(gtk::AccessibleRole::Heading).build();
        l.add_css_class("mac-widget-label");
        head.append(&l);
        let line = small("");
        line.set_hexpand(true);
        line.set_xalign(1.0);
        line.set_ellipsize(gtk::pango::EllipsizeMode::End);
        head.append(&line);
        let text = gtk::Label::builder()
            .xalign(0.0)
            .yalign(0.0)
            .vexpand(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(6)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .margin_top(12)
            .margin_bottom(16)
            .build();
        text.set_size_request(-1, 62);
        text.add_css_class("mac-clip");
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::ScaleDown)
            .halign(gtk::Align::Start)
            .can_shrink(true)
            .build();
        // As wide as the card allows, never higher than this.
        let frame = adw::Clamp::builder()
            .orientation(gtk::Orientation::Vertical)
            .maximum_size(PICTURE_H)
            .tightening_threshold(PICTURE_H)
            .child(&picture)
            .margin_top(12)
            .margin_bottom(16)
            .visible(false)
            .build();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&main);
        row.append(&copy);
        root.append(&head);
        root.append(&text);
        root.append(&frame);
        root.append(&row);
        Board { root, line, text, picture, frame, main, copy, shown: Cell::new(None) }
    }

    fn show(&self, clip: &Clip) {
        let picture = clip.kind == ClipKind::Image;
        self.text.set_visible(!picture);
        self.frame.set_visible(picture);
        if self.shown.replace(Some(clip.id)) == Some(clip.id) {
            return;
        }
        self.line.set_text(&clip.describe());
        self.text.remove_css_class("none");
        if clip.kind.is_masked() {
            self.text.add_css_class("hidden");
        } else {
            self.text.remove_css_class("hidden");
        }
        self.text.set_text(&clip.preview());
        self.picture.set_paintable(None::<&gdk::Paintable>);
        if let Payload::Image { bytes, .. } = clip.payload() {
            self.decode(bytes.clone(), clip.id);
        }
    }

    /// Decodes off the main loop: a photo takes a while.
    fn decode(&self, bytes: Vec<u8>, id: u64) {
        let picture = self.picture.downgrade();
        let shown = Rc::new(Cell::new(id));
        glib::spawn_future_local(async move {
            let made = gtk::gio::spawn_blocking(move || gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()).await;
            if let (Some(p), Ok(Some(t)), true) = (picture.upgrade(), made, shown.get() == id) {
                p.set_paintable(Some(&t));
            }
        });
    }

    fn say(&self, line: &str, s: &str) {
        self.shown.set(None);
        self.text.set_visible(true);
        self.frame.set_visible(false);
        self.picture.set_paintable(None::<&gdk::Paintable>);
        self.line.set_text(line);
        self.text.remove_css_class("hidden");
        self.text.add_css_class("none");
        self.text.set_text(s);
    }
}

struct View {
    ctx: Ctx,
    clips: Rc<ClipboardSync>,
    link: Rc<LinkWatch>,
    demo: bool,
    offline: Offline,
    body: gtk::Box,
    here: Board,
    phone: Board,
    status: gtk::Label,
    auto: gtk::Switch,
    auto_row: Row,
    syncing: Cell<bool>,
    pending: Cell<bool>,
    lately: Part,
    list: List,
    rows: RefCell<HashMap<u64, Row>>,
    order: RefCell<Vec<u64>>,
    none: Row,
}

pub fn build(ctx: &Ctx) -> Rc<Page> {
    super::apps_css::install();
    let f = features::start(ctx);
    let clips = Rc::clone(&f.clipboard);
    let demo = crate::design::demo::enabled();
    let link = LinkWatch::new(ctx, demo);
    let page = Page::new("Clipboard");

    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    let boards = Columns::new(280, 2, 12);
    let send = primary("Send to phone", Some(ic::SEND));
    let again = icon_button(ic::ROTATE, "Look at this clipboard again");
    let here = Board::new(ic::COMPUTER, Tint::Desktop, "This computer", send.clone(), again.clone());
    let get = button("Copy to this computer", Some(ic::COPY), Kind::Normal);
    let extra = icon_button(ic::ROTATE, "");
    extra.set_visible(false);
    let phone = Board::new(ic::PHONE, Tint::Phone, "Phone", get.clone(), extra);
    boards.add(&here.root);
    boards.add(&phone.root);
    body.append(&boards);
    let status = small("");
    status.set_accessible_role(gtk::AccessibleRole::Status);
    status.set_margin_start(4);
    status.set_wrap(true);
    body.append(&status);

    let options = List::new();
    let auto = switch(false, "Sync the clipboard automatically");
    let auto_row = Row::new("Sync automatically").subtitle("").wrap().icon(ic::SWAP, Tint::Muted).trailing(&auto);
    options.add(&auto_row);
    body.append(&options.root);

    let lately = section("Recently synced");
    let list = List::new();
    lately.add(&list.root);
    let none = Row::new("Nothing synced yet").subtitle("What goes from one device to the other is listed here for an hour.").wrap();
    let note = small("Kept in memory only. Forgotten when the screen locks or Conduit quits.");
    note.set_wrap(true);
    note.set_margin_start(4);
    lately.add(&note);
    body.append(&lately.root);
    page.add(&body);
    let offline = Offline::new(ctx, ic::CLIPBOARD, "copied texts");
    page.add(&offline.root);

    let v = Rc::new(View {
        ctx: ctx.clone(),
        clips: Rc::clone(&clips),
        link: Rc::clone(&link),
        demo,
        offline,
        body,
        here,
        phone,
        status,
        auto: auto.clone(),
        auto_row,
        syncing: Cell::new(false),
        pending: Cell::new(false),
        lately,
        list,
        rows: RefCell::default(),
        order: RefCell::default(),
        none,
    });
    v.list.add(&v.none);

    let on = |f: fn(&Rc<View>)| {
        let weak = Rc::downgrade(&v);
        move || {
            if let Some(v) = weak.upgrade() {
                f(&v);
            }
        }
    };
    let go = on(|v| match (v.demo, v.clips.here()) {
        // What the card shows, so a sample never reads the real clipboard.
        (true, Here::Clip(c)) => v.clips.send_clip(&c),
        _ => v.clips.push_to_phone(),
    });
    send.connect_clicked(move |_| go());
    let go = on(|v| if !v.demo { v.clips.pull_from_phone() });
    get.connect_clicked(move |_| go());
    let go = on(|v| v.clips.look_here());
    again.connect_clicked(move |_| go());
    let go = on(|v| v.clips.clear_clips());
    v.lately.link.connect_clicked(move |_| go());
    let weak = Rc::downgrade(&v);
    auto.connect_active_notify(move |s| {
        if let Some(v) = weak.upgrade().filter(|v| !v.syncing.get()) {
            crate::session::set_clipboard_autosync(&v.ctx, s.is_active());
        }
    });
    for obs in [&clips.changed, &clips.clips_changed] {
        obs.add(on(View::schedule));
    }
    let go = on(View::schedule);
    link.connect(move |_| go());
    let go = on(View::schedule);
    ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::SETTINGS | Changes::PHONE_INFO) {
            go();
        }
    });
    let go = on(|v| {
        v.clips.look_here();
        v.clips.look_there();
        v.schedule();
    });
    v.body.connect_map(move |_| go());
    let weak = Rc::downgrade(&v);
    glib::timeout_add_seconds_local(30, move || match weak.upgrade() {
        Some(v) => {
            if v.body.is_mapped() {
                v.schedule();
            }
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
    v.render();
    let root = page.root.clone();
    let keep = RefCell::new(Some(v));
    root.connect_destroy(move |_| {
        keep.take();
    });
    page
}

impl View {
    fn schedule(self: &Rc<Self>) {
        if self.pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(v) = weak.upgrade() {
                v.pending.set(false);
                v.render();
            }
        });
    }

    fn render(self: &Rc<Self>) {
        let link = self.link.get();
        // This computer's side and what was synced stay useful while the phone is away for a while;
        // without a phone there is nothing to sync with.
        let away = matches!(link, Link::Unpaired | Link::Starting);
        self.offline.update(link);
        self.offline.root.set_visible(away);
        self.body.set_visible(!away);
        if away {
            return;
        }
        let live = link == Link::Live;
        let busy = self.clips.is_busy();
        let name = if self.demo { crate::design::demo::MAC_PHONE.to_owned() } else { self.ctx.state.with(|d| d.phone_name()) };

        let h = self.clips.here();
        match &h {
            Here::Clip(c) => self.here.show(c),
            Here::Empty => self.here.say("Empty", "Copy a text or an image and it can go to the phone from here."),
            Here::Concealed => self.here.say("Private", "A password manager put this here and asked that nobody reads it. Conduit doesn't."),
            Here::Unknown if !self.clips.has_backend() => {
                self.here.say("Not readable", "Install wl-clipboard (Wayland) or xclip (X11) so Conduit can read this clipboard.");
            }
            Here::Unknown => self.here.say("", "Reading this clipboard…"),
        }
        self.here.main.set_sensitive(live && !busy && matches!(h, Here::Clip(_) | Here::Unknown) && (self.demo || self.clips.has_backend()));
        self.here.copy.set_visible(self.clips.has_backend() && !self.clips.is_watching() && !self.demo);

        match self.clips.there() {
            Some(c) => self.phone.show(&c),
            None if live => self.phone.say("", "Android shows its clipboard only while the Conduit app is open there. Open it, then copy it to this computer."),
            None => self.phone.say("Not connected", &format!("{name} is not connected.")),
        }
        self.phone.main.set_sensitive(live && !busy);

        let status = self.clips.status().unwrap_or_default();
        self.status.set_text(&status);
        self.status.set_visible(!status.is_empty());
        let on = self.ctx.settings.borrow().clipboard_autosync;
        self.syncing.set(true);
        self.auto.set_active(on);
        self.syncing.set(false);
        self.auto_row.set_subtitle(if on && live && !self.demo && !self.clips.is_watching() {
            "What you copy on the phone comes here. This desktop does not report what you copy, so send that with the button."
        } else {
            "What you copy on one device can be pasted on the other. One-time codes and password managers stay out."
        });
        self.render_list(live && !busy);
    }

    fn render_list(self: &Rc<Self>, can_send: bool) {
        let clips = self.clips.clips();
        self.lately.set_link(if clips.is_empty() { "" } else { "Clear" });
        self.none.root.set_visible(clips.is_empty());
        let now = policy::now_ms();
        let order: Vec<u64> = clips.iter().map(|c| c.id).collect();
        if *self.order.borrow() != order {
            // At most twenty rows, and only what changed is made anew.
            let mut rows = self.rows.borrow_mut();
            for r in rows.values() {
                self.list.remove(r);
            }
            rows.retain(|id, _| order.contains(id));
            for c in &clips {
                let r = rows.entry(c.id).or_insert_with(|| self.row(c));
                self.list.add(r);
            }
            self.order.replace(order);
        }
        for c in &clips {
            if let Some(r) = self.rows.borrow().get(&c.id) {
                r.set_detail(&home::age_text(now, c.at_ms));
                if let Some(b) = r.root.child().and_then(|l| find_send(&l)) {
                    b.set_sensitive(can_send);
                }
            }
        }
    }

    fn row(self: &Rc<Self>, c: &Rc<Clip>) -> Row {
        let path = match c.kind {
            ClipKind::Text => ic::TEXT,
            ClipKind::Link => ic::LINK,
            ClipKind::Code | ClipKind::Secret => ic::LOCK,
            ClipKind::Image => ic::PHOTO,
        };
        let from = match c.from {
            Side::Phone => "from the phone",
            Side::Here => "from this computer",
        };
        let act = |weak: Weak<View>, c: &Rc<Clip>, f: fn(&Rc<View>, &Clip)| {
            let c = Rc::downgrade(c);
            move || {
                // Only a clip that is still kept: a forgotten one is gone for its buttons too.
                if let Some((v, c)) = weak.upgrade().zip(c.upgrade()) {
                    f(&v, &c);
                }
            }
        };
        let copy = button("Copy", None, Kind::Normal);
        copy.add_css_class("compact");
        let run = act(Rc::downgrade(self), c, |v, c| v.clips.copy_clip(c));
        copy.connect_clicked(move |b| {
            run();
            set_button(b, "Copied", None);
            let b = b.downgrade();
            glib::timeout_add_local_once(Duration::from_secs(2), move || {
                if let Some(b) = b.upgrade() {
                    set_button(&b, "Copy", None);
                }
            });
        });
        let send = icon_button(ic::SEND, "Send to the phone");
        send.set_widget_name(SEND);
        let run = act(Rc::downgrade(self), c, |v, c| v.clips.send_clip(c));
        send.connect_clicked(move |_| run());
        let gone = icon_button(ic::CLOSE, "Remove from this list");
        let run = act(Rc::downgrade(self), c, |v, c| v.clips.forget_clip(c.id));
        gone.connect_clicked(move |_| run());
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        for w in [&copy, &send, &gone] {
            tools.append(w);
        }
        let one_line = c.preview().split_whitespace().collect::<Vec<_>>().join(" ");
        let i = icon(path, 20).weight(1.6);
        i.add_css_class("mac-mut");
        let r = Row::new(&one_line).subtitle(&format!("{}, {from}", c.describe())).leading(&i).trailing(&tools);
        set_accessible_label(&r.root, &format!("{}, {from}", c.describe()), false);
        r
    }
}

const SEND: &str = "mac-clip-send";

/// The send button of a row.
fn find_send(w: &gtk::Widget) -> Option<gtk::Widget> {
    if w.widget_name() == SEND {
        return Some(w.clone());
    }
    let mut next = w.first_child();
    while let Some(c) = next {
        if let Some(f) = find_send(&c) {
            return Some(f);
        }
        next = c.next_sibling();
    }
    None
}
