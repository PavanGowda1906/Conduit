//! The page Phone: the running picture in numbers (or the start), today's captures, the newest
//! notifications and a place to drop files. The phone itself is in the pane beside it.

use super::parts::{LiveCard, Notes, Shots};
use crate::design::mac::{self, tokens, DropZone, Page};
use crate::mirror::model::StageMode;
use crate::mirror::popovers::Kind;
use crate::ui::{Ctx, Section};
use gtk::prelude::*;
use gtk::glib;
use std::cell::Cell;
use std::rc::Rc;

/// Keeps `card` in step with the mirror while the page is shown, for as long as the page lives.
pub(super) fn follow(page: &Rc<Page>, card: &Rc<LiveCard>, mode: StageMode) {
    let Some(pane) = crate::mirror::page::existing() else { return };
    let c = Rc::clone(pane.controller());
    let (weak, k, at) = (Rc::downgrade(&c), Rc::downgrade(card), page.root.downgrade());
    c.connect_changed(move || {
        if let (Some(c), Some(k), Some(_)) = (weak.upgrade(), k.upgrade(), at.upgrade().filter(|r| r.is_mapped())) {
            k.follow(&c.model());
        }
    });
    let card = Rc::clone(card);
    page.root.connect_map(move |_| {
        // The page of a mode that does not run asks for its own route and settings.
        if !c.phase().is_running() && c.mode() != mode {
            c.set_mode(mode);
        }
        card.follow(&c.model());
        if mode == StageMode::Screen {
            c.opened();
        }
    });
}

/// Content this narrow (a small window, or the phone beside it) has thinner cards with fewer words.
const THIN: i32 = 440;

/// Runs `f` with the width of the page's content and whether that is little, whenever it changes.
pub(super) fn on_width(page: &Rc<Page>, f: impl Fn(i32, bool) + 'static) {
    let Some(s) = &page.scroller else { return };
    let (weak, last, f) = (Rc::downgrade(page), Rc::new(Cell::new(0)), Rc::new(f));
    s.hadjustment().connect_page_size_notify(move |a| {
        let gutter = if weak.upgrade().is_some_and(|p| p.is_narrow()) { tokens::GUTTER_NARROW } else { tokens::GUTTER };
        let w = (a.page_size() as i32).min(tokens::CONTENT_W + 2 * gutter) - 2 * gutter;
        if last.replace(w) != w {
            // Widgets can't come and go while sizes are given out.
            let (last, f) = (Rc::clone(&last), Rc::clone(&f));
            glib::idle_add_local_once(move || {
                if last.get() == w {
                    f(w, w < THIN);
                }
            });
        }
    });
}

/// A link that opens everything else the phone's picture offers.
pub(super) fn more_link(s: &mac::Section) {
    s.set_link("More");
    s.link.set_tooltip_text(Some("Full screen, typing, volume, quality in numbers, connection"));
    s.link.connect_clicked(|b| {
        if let Some(p) = crate::mirror::page::existing() {
            p.stage().open_at(Kind::More, b.upcast_ref());
        }
    });
}

pub fn build(ctx: &Ctx) -> Rc<Page> {
    let page = Page::new("Phone");
    let Some(pane) = crate::mirror::page::existing() else { return page };
    page.column.set_spacing(20);

    let live = mac::section("Live picture");
    more_link(&live);
    let card = LiveCard::new(ctx, pane.controller(), &pane.actions(), StageMode::Screen);
    live.add(&card.root);

    let all = crate::mirror::captures::captures(ctx);
    let shots = mac::section_link("Captures", "Open folder", move || all.open_folder(false));
    let (row, small) = (Shots::new(ctx, false, false), Shots::new(ctx, true, false));
    shots.add(&row.root).add(&small.root);

    let go = ctx.clone();
    let notes = mac::section_link("Notifications", "Show all", move || go.navigate(Section::Alerts));
    let (rows, few) = (Notes::new(ctx, false), Notes::new(ctx, true));
    notes.add(&rows.root).add(&few.root);

    let clip = mac::section("Clipboard");
    let c = crate::features::start(ctx).clipboard.clone();
    let words = mac::wrapped(mac::value("Take what you copied on the phone, or send what you copied here."));
    let both = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    both.set_homogeneous(true);
    both.set_margin_top(10);
    let (get, send) = (mac::button("Copy", None, mac::Kind::Normal), mac::button("Send mine", None, mac::Kind::Normal));
    get.set_tooltip_text(Some("Copies the phone's clipboard to this computer"));
    send.set_tooltip_text(Some("Sends this computer's clipboard to the phone"));
    let c2 = Rc::clone(&c);
    get.connect_clicked(move |_| c.pull_from_phone());
    send.connect_clicked(move |_| c2.push_to_phone());
    both.append(&get);
    both.append(&send);
    let body = mac::card_padded(14);
    body.append(&words);
    body.append(&both);
    clip.add(&body);

    let take = Rc::downgrade(&pane);
    let drop = DropZone::new("Drop files or an app here to send them to your phone", 84, move |paths| {
        if let Some(p) = take.upgrade() {
            p.take_files(paths);
        }
    });

    page.add(&live.root);
    page.add(&shots.root);
    page.add(&notes.root);
    page.add(&clip.root);
    page.add(&drop.root);

    // In a narrow column the notifications come first and the pictures lose their words.
    let column = page.column.clone();
    let (top, mid) = (live.root.clone(), shots.root.clone());
    let (n, cl) = (notes.root.clone(), clip.root.clone());
    let card2 = Rc::clone(&card);
    let wide = Rc::clone(&row);
    let arrange = move |narrow: bool| {
        card2.set_narrow(narrow);
        row.root.set_visible(!narrow);
        small.root.set_visible(narrow);
        rows.root.set_visible(!narrow);
        few.root.set_visible(narrow);
        cl.set_visible(narrow);
        if narrow {
            column.reorder_child_after(&n, Some(&top));
        } else {
            column.reorder_child_after(&n, Some(&mid));
        }
        column.set_spacing(if narrow { 16 } else { 20 });
        drop.root.set_size_request(-1, if narrow { 62 } else { 84 });
        drop.label.set_text(if narrow { "Drop files to send" } else { "Drop files or an app here to send them to your phone" });
    };
    arrange(false);
    let was = Cell::new(false);
    on_width(&page, move |w, thin| {
        if was.replace(thin) != thin {
            arrange(thin);
        }
        wide.set_width(w);
    });
    follow(&page, &card, StageMode::Screen);
    page
}
