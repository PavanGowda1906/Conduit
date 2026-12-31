//! "Call a number" (the Mac app's `CallNumberSheet.swift`): it closes by itself once the phone has the call, which then
//! shows like any other.

use crate::design::widgets::pixel::{self, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::calls::CallAwareness;
use crate::ui::alerts::one_phone;
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_scrcpy::dial::{OwnCall, PhoneNumber};
use std::cell::Cell;
use std::rc::Rc;

const WIDTH: i32 = 420;

/// `number`: filled in, not called: Enter in a search must not place a call.
pub fn present(ctx: &Ctx, number: Option<PhoneNumber>) {
    let calls = Rc::clone(&crate::features::start(ctx).calls);
    let dialog = adw::Dialog::new();
    dialog.set_title(OwnCall::TITLE);
    dialog.set_content_width(WIDTH);
    dialog.add_css_class("cg-phones-dialog");

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let (badge, _) = pixel::circle("call", 40, 20, true);
    badge.add_css_class("px-lit");
    head.append(&badge);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let title = text(OwnCall::TITLE, &["cg-section-title", "cg-ink"]);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    words.append(&title);
    let about = text(OwnCall::DETAIL, &["cg-body", "cg-ink-muted"]);
    about.set_wrap(true);
    words.append(&about);
    head.append(&words);

    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some("Phone number"));
    entry.set_input_purpose(gtk::InputPurpose::Phone);
    set_accessible_label(&entry, "Phone number", false);
    if let Some(n) = &number {
        entry.set_text(n.shown());
    }
    let status = text("", &["cg-label", "cg-ink-muted"]);
    status.set_wrap(true);
    let close = PillButton::new("", "Close", Role::Surface).button;
    let call = PillButton::new("call", "Call", Role::Primary).button;
    let last = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    last.set_halign(gtk::Align::End);
    last.append(&close);
    last.append(&call);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    for side in [gtk::Box::set_margin_top, gtk::Box::set_margin_bottom, gtk::Box::set_margin_start, gtk::Box::set_margin_end] {
        side(&body, 24);
    }
    for w in [head.upcast_ref::<gtk::Widget>(), entry.upcast_ref(), status.upcast_ref(), last.upcast_ref()] {
        body.append(w);
    }
    let bar = adw::ToolbarView::new();
    bar.set_content(Some(&body));
    dialog.set_child(Some(&bar));

    let render: Rc<dyn Fn()> = {
        let (calls, entry, call, status) = (Rc::downgrade(&calls), entry.downgrade(), call.downgrade(), status.downgrade());
        Rc::new(move || {
            let (Some(calls), Some(entry), Some(call), Some(status)) = (calls.upgrade(), entry.upgrade(), call.upgrade(), status.upgrade())
            else {
                return;
            };
            let busy = calls.own.borrow().is_starting();
            entry.set_editable(!busy);
            call.set_sensitive(!busy && PhoneNumber::parse(&entry.text()).is_some());
            let line = calls.own_line();
            status.set_visible(line.is_some());
            status.set_text(line.as_deref().unwrap_or_default());
        })
    };
    render();
    let (again, weak, window) = (Rc::clone(&render), Rc::downgrade(&calls), dialog.downgrade());
    // Opened during a call that began here: it closes only for the next one.
    let was_up = Cell::new(calls.own.borrow().is_up());
    let seen = calls.own_changed.add(move || {
        again();
        if let (Some(calls), Some(d)) = (weak.upgrade(), window.upgrade()) {
            let is_up = calls.own.borrow().is_up();
            if is_up && !was_up.replace(is_up) {
                d.close();
            }
        }
    });
    let (again, weak) = (Rc::clone(&render), Rc::downgrade(&calls));
    entry.connect_changed(move |_| {
        if let Some(calls) = weak.upgrade() {
            calls.forget_own_line();
        }
        again();
    });
    let weak = Rc::downgrade(&calls);
    entry.connect_activate(move |e| dial(weak.upgrade(), e));
    let (weak, typed) = (Rc::downgrade(&calls), entry.downgrade());
    call.connect_clicked(move |_| {
        if let Some(e) = typed.upgrade() {
            dial(weak.upgrade(), &e);
        }
    });
    let weak = dialog.downgrade();
    close.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.close();
        }
    });
    dialog.set_focus(Some(&entry));
    one_phone(ctx, &dialog);
    let keep = Rc::clone(&calls);
    dialog.connect_closed(move |_| {
        keep.own_changed.remove(seen);
        keep.forget_own_line();
    });
    dialog.present(ctx.front_window().as_ref());
}

fn dial(calls: Option<Rc<CallAwareness>>, entry: &gtk::Entry) {
    match (calls, PhoneNumber::parse(&entry.text())) {
        (Some(calls), Some(n)) => calls.call_number(n),
        _ => entry.error_bell(),
    }
}
