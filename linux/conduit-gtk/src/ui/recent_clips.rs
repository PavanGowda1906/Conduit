//! Recent Clips: what went over the clipboard in the last hour, to copy or send again (the Mac app's
//! `RecentClipsSheet.swift`). Opened from Home's Clipboard card and the command bar.
//!
//! The list is [`ClipboardSync::clips`]: in memory only, and gone when the screen locks, another phone takes
//! over or Conduit quits. One-time codes and what looks like a password stay hidden ([`Clip::preview`]).

use crate::design::icon::{self, sym};
use crate::design::widgets::pixel::{self, PillButton, Role};
use crate::design::widgets::text;
use crate::features::clipboard::{ClipboardSync, Payload};
use crate::features::clips::{Clip, ClipKind, Side};
use crate::state::Changes;
use crate::ui::phonefs::preview::decode;
use crate::ui::{home, Ctx};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const WIDTH: i32 = 560;
const PICTURE: i32 = 44;

fn symbol(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Text => "notes",
        ClipKind::Link => sym::LINK,
        ClipKind::Code => "password",
        ClipKind::Secret => sym::LOCK,
        ClipKind::Image => "image",
    }
}

/// "Text, 24 characters · from the phone · 18:25".
fn line(c: &Clip) -> String {
    let from = match c.from {
        Side::Phone => "from the phone",
        Side::Here => "from this computer",
    };
    format!("{} · {from} · {}", c.describe(), home::clock(c.at_ms))
}

struct Sheet {
    clips: Rc<ClipboardSync>,
    list: gtk::Box,
    none: gtk::Box,
    scroll: gtk::ScrolledWindow,
    clear: gtk::Button,
    /// The clips shown, by id.
    shown: RefCell<Vec<u64>>,
    sends: RefCell<Vec<gtk::Button>>,
    live: Cell<bool>,
}

pub fn present(ctx: &Ctx, clips: &Rc<ClipboardSync>) {
    let dialog = adw::Dialog::new();
    dialog.set_title("Recent Clips");
    dialog.set_content_width(WIDTH);
    dialog.add_css_class("cg-phones-dialog");
    let bar = adw::ToolbarView::new();
    bar.set_top_bar_style(adw::ToolbarStyle::Flat);
    bar.add_top_bar(&adw::HeaderBar::new());

    let about = text("Kept in memory for an hour. Gone when this computer locks or Conduit quits.", &["cg-body", "cg-ink-muted"]);
    about.set_wrap(true);
    let list = pixel::group();
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(420)
        .child(&list)
        .build();
    let none = pixel::empty(
        sym::CLIPBOARD,
        "Nothing went over the clipboard yet",
        "Use Send or Get on Home, or turn on Shared clipboard in Settings.",
    );
    let clear = PillButton::new("delete", "Clear all", Role::Surface).button;
    clear.set_halign(gtk::Align::Start);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    for side in [gtk::Box::set_margin_start, gtk::Box::set_margin_end, gtk::Box::set_margin_bottom] {
        side(&body, 24);
    }
    body.append(&about);
    body.append(&scroll);
    body.append(&none);
    body.append(&clear);
    bar.set_content(Some(&body));
    dialog.set_child(Some(&bar));

    let sheet = Rc::new(Sheet {
        clips: Rc::clone(clips),
        list,
        none,
        scroll,
        clear,
        shown: RefCell::default(),
        sends: RefCell::default(),
        live: Cell::new(ctx.state.with(|d| d.is_active())),
    });
    sheet.render();
    let weak = Rc::downgrade(&sheet);
    let seen = clips.clips_changed.add(move || {
        if let Some(s) = weak.upgrade() {
            s.render();
        }
    });
    let weak = Rc::downgrade(&sheet);
    let link = ctx.state.listen(move |d, ch| {
        if let Some(s) = weak.upgrade().filter(|_| ch.contains(Changes::SESSION)) {
            s.live.set(d.is_active());
            s.allow_sending();
        }
    });
    let weak = Rc::downgrade(&sheet);
    sheet.clear.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.clips.clear_clips();
        }
    });
    let (keep, ctx2) = (RefCell::new(Some(sheet)), ctx.clone());
    dialog.connect_closed(move |_| {
        if let Some(s) = keep.take() {
            s.clips.clips_changed.remove(seen);
            ctx2.state.unlisten(link);
        }
    });
    dialog.present(ctx.front_window().as_ref());
}

impl Sheet {
    fn render(self: &Rc<Self>) {
        let clips = self.clips.clips();
        let ids: Vec<u64> = clips.iter().map(|c| c.id).collect();
        self.none.set_visible(clips.is_empty());
        self.scroll.set_visible(!clips.is_empty());
        self.clear.set_visible(!clips.is_empty());
        if *self.shown.borrow() == ids {
            return;
        }
        while let Some(w) = self.list.first_child() {
            self.list.remove(&w);
        }
        self.sends.borrow_mut().clear();
        for c in &clips {
            self.list.append(&self.row(c));
        }
        pixel::mark_ends(&self.list);
        self.shown.replace(ids);
        self.allow_sending();
    }

    fn allow_sending(&self) {
        for b in self.sends.borrow().iter() {
            b.set_sensitive(self.live.get());
        }
    }

    fn row(self: &Rc<Self>, c: &Rc<Clip>) -> gtk::Box {
        let r = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        r.add_css_class("px-row");
        r.append(&badge(c));
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let shown = text(&c.preview(), &["cg-body", "cg-ink"]);
        shown.set_wrap(true);
        shown.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        shown.set_lines(2);
        shown.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&shown);
        let about = text(&line(c), &["cg-caption", "cg-ink-muted"]);
        about.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&about);
        r.append(&col);

        // Only a clip that is still kept: a forgotten one is gone for its buttons too.
        let on = |f: fn(&Rc<ClipboardSync>, &Clip)| {
            let (clips, c) = (Rc::downgrade(&self.clips), Rc::downgrade(c));
            move || {
                if let Some((clips, c)) = clips.upgrade().zip(c.upgrade()) {
                    f(&clips, &c);
                }
            }
        };
        let copy = pixel::round_button("content_copy", 17, "Copy on this computer");
        let act = on(|clips, c| clips.copy_clip(c));
        copy.connect_clicked(move |b| {
            act();
            show_symbol(b, "check");
            let b = b.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                if let Some(b) = b.upgrade() {
                    show_symbol(&b, "content_copy");
                }
            });
        });
        let send = pixel::round_button("mobile_share", 17, "Send to the phone");
        let act = on(|clips, c| clips.send_clip(c));
        send.connect_clicked(move |_| act());
        let gone = pixel::round_button(sym::CLOSE, 17, "Remove from this list");
        let act = on(|clips, c| clips.forget_clip(c.id));
        gone.connect_clicked(move |_| act());
        for b in [&copy, &send, &gone] {
            b.set_valign(gtk::Align::Center);
            r.append(b);
        }
        self.sends.borrow_mut().push(send);
        r
    }
}

fn show_symbol(b: &gtk::Button, symbol: &str) {
    b.set_child(Some(&icon::icon(symbol, 17, false)));
}

/// What kind of clip it is, or the picture itself.
fn badge(c: &Clip) -> gtk::Widget {
    let (circle, _) = pixel::circle(symbol(c.kind), PICTURE, 19, false);
    let Payload::Image { bytes, .. } = c.payload() else { return circle.upcast() };
    let stack = gtk::Stack::builder().valign(gtk::Align::Center).overflow(gtk::Overflow::Hidden).build();
    stack.set_size_request(PICTURE, PICTURE);
    stack.add_css_class("cg-clip-picture");
    stack.add_child(&circle);
    let (weak, bytes) = (stack.downgrade(), bytes.clone());
    glib::spawn_future_local(async move {
        // Decoded small and off the main loop: a photo takes a while.
        let made = gtk::gio::spawn_blocking(move || decode(&bytes, PICTURE * 4)).await;
        if let (Some(s), Ok(Some(t))) = (weak.upgrade(), made) {
            let p = gtk::Picture::builder().paintable(&t).content_fit(gtk::ContentFit::Cover).can_shrink(true).build();
            s.add_child(&p);
            s.set_visible_child(&p);
        }
    });
    stack.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_says_what_and_where_from_but_never_the_content() {
        let c = |from, t: &str| Clip::new(1, from, 0, false, Payload::Text(t.into()));
        assert!(line(&c(Side::Phone, "hello")).starts_with("Text, 5 characters · from the phone · "));
        let code = line(&c(Side::Here, "482913"));
        assert!(code.starts_with("One-time code, hidden · from this computer · ") && !code.contains("482913"), "{code}");
    }

    #[test]
    fn hidden_clips_look_hidden() {
        assert_eq!(symbol(ClipKind::Secret), sym::LOCK);
        assert_eq!(symbol(ClipKind::Code), "password");
    }
}
