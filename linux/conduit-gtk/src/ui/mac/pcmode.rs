//! PC Mode: the old page until the new one is written.

use super::offline::Offline;
use crate::design::mac::{ic, Page};
use crate::ui::alerts::{Link, LinkWatch};
use crate::ui::Ctx;
use gtk::prelude::*;
use std::rc::Rc;

pub fn build(ctx: &Ctx) -> Rc<Page> {
    let card = crate::ui::pcmode::build(ctx);
    let offline = Offline::new(ctx, ic::DESKTOP, "apps");
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&card);
    col.append(&offline.root);
    let watch = LinkWatch::new(ctx, crate::design::demo::enabled());
    let s = crate::scrcpy_ui::get(ctx);
    let (w, scrcpy) = (Rc::downgrade(&watch), Rc::downgrade(&s));
    let show = Rc::new(move || {
        let (Some(w), Some(s)) = (w.upgrade(), scrcpy.upgrade()) else { return };
        let link = w.get();
        // With a cable it works without Conduit's own link, and what it left behind has to be seen.
        let away = link != Link::Live && crate::ui::pcmode::only_the_phone_is_missing(&s);
        offline.update(link);
        offline.root.set_visible(away);
        card.set_visible(!away);
    });
    show();
    let f = Rc::clone(&show);
    watch.connect(move |_| f());
    s.changed.add(move || show());
    let page = Page::fill("PC Mode", &col, true);
    // The page keeps it: nothing else asks for it.
    col.connect_destroy(move |_| {
        let _ = &watch;
    });
    page
}
