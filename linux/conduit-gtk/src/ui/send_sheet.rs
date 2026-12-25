//! Send to Phone: a link, a file or a drop in one sheet, with how it went (the Mac app's `SendToPhoneSheet.swift`).
//! Several files at once and the link that is on the clipboard already are Linux's own.

use crate::design::icon::sym;
use crate::design::widgets::pixel::{self, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::handoff::Handoff;
use crate::features::policy;
use crate::ui::alerts::{files_of, one_phone};
use crate::ui::Ctx;
use adw::prelude::*;
use gtk::{gdk, gio};
use std::cell::RefCell;
use std::rc::Rc;

const WIDTH: i32 = 480;

/// Whether "Send Link" can be pressed.
fn can_send_link(typed: &str, sending: bool) -> bool {
    !typed.trim().is_empty() && !sending
}

struct Sheet {
    ctx: Ctx,
    handoff: Rc<Handoff>,
    link: gtk::Entry,
    send: gtk::Button,
    choose: gtk::Button,
    status: gtk::Label,
}

pub fn present(ctx: &Ctx) {
    let handoff = Rc::clone(&crate::features::start(ctx).handoff);
    let dialog = adw::Dialog::new();
    dialog.set_title("Send to Phone");
    dialog.set_content_width(WIDTH);
    dialog.add_css_class("cg-phones-dialog");

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let (badge, _) = pixel::circle("upload_file", 40, 20, true);
    badge.add_css_class("px-lit");
    head.append(&badge);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let title = text("Send to Phone", &["cg-section-title", "cg-ink"]);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    words.append(&title);
    let about = text("Links open from a notification. Files land in Download/Conduit.", &["cg-body", "cg-ink-muted"]);
    about.set_wrap(true);
    words.append(&about);
    head.append(&words);

    let link = gtk::Entry::new();
    link.set_placeholder_text(Some("https://…"));
    link.set_hexpand(true);
    link.set_input_purpose(gtk::InputPurpose::Url);
    set_accessible_label(&link, "Link to send", false);
    let send = PillButton::new(sym::LINK, "Send Link", Role::Primary).button;
    let first = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    first.append(&link);
    first.append(&send);

    let choose = PillButton::new("upload_file", "Choose File…", Role::Surface).button;
    let or_drop = text("or drop a file here", &["cg-label", "cg-ink-muted"]);
    or_drop.set_ellipsize(gtk::pango::EllipsizeMode::End);
    or_drop.set_hexpand(true);
    let close = PillButton::new("", "Close", Role::Surface).button;
    let second = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    second.append(&choose);
    second.append(&or_drop);
    second.append(&close);

    let status = text("", &["cg-label", "cg-ink-muted"]);
    status.set_wrap(true);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    for side in [gtk::Box::set_margin_top, gtk::Box::set_margin_bottom, gtk::Box::set_margin_start, gtk::Box::set_margin_end] {
        side(&body, 24);
    }
    for w in [head.upcast_ref::<gtk::Widget>(), first.upcast_ref(), second.upcast_ref(), status.upcast_ref()] {
        body.append(w);
    }
    // While something hangs over the sheet.
    let hint = gtk::Label::new(None);
    hint.add_css_class("px-drop");
    hint.set_can_target(false);
    hint.set_visible(false);
    let over = gtk::Overlay::new();
    over.set_child(Some(&body));
    over.add_overlay(&hint);
    crate::ui::home::add_send_drop(&handoff, &hint, &over);
    let bar = adw::ToolbarView::new();
    bar.set_content(Some(&over));
    dialog.set_child(Some(&bar));

    let sheet = Rc::new(Sheet { ctx: ctx.clone(), handoff, link, send, choose, status });
    sheet.render();
    let weak = Rc::downgrade(&sheet);
    let seen = sheet.handoff.changed.add(move || {
        if let Some(s) = weak.upgrade() {
            s.render();
        }
    });
    let weak = Rc::downgrade(&sheet);
    sheet.link.connect_changed(move |_| {
        if let Some(s) = weak.upgrade() {
            s.render();
        }
    });
    let weak = Rc::downgrade(&sheet);
    sheet.link.connect_activate(move |_| {
        if let Some(s) = weak.upgrade() {
            s.send_link();
        }
    });
    let weak = Rc::downgrade(&sheet);
    sheet.send.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.send_link();
        }
    });
    let weak = Rc::downgrade(&sheet);
    sheet.choose.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.choose_files();
        }
    });
    let weak = dialog.downgrade();
    close.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.close();
        }
    });
    sheet.offer_copied_link();
    dialog.set_focus(Some(&sheet.link));
    one_phone(ctx, &dialog);
    let keep = RefCell::new(Some(sheet));
    dialog.connect_closed(move |_| {
        if let Some(s) = keep.take() {
            s.handoff.changed.remove(seen);
        }
    });
    dialog.present(ctx.front_window().as_ref());
}

impl Sheet {
    fn render(&self) {
        let sending = self.handoff.is_sending();
        self.send.set_sensitive(can_send_link(&self.link.text(), sending));
        self.choose.set_sensitive(!sending);
        let status = self.handoff.status();
        self.status.set_visible(status.is_some());
        self.status.set_text(status.as_deref().unwrap_or_default());
    }

    fn send_link(&self) {
        let typed = self.link.text().to_string();
        if !can_send_link(&typed, self.handoff.is_sending()) {
            return;
        }
        // Kept when it did not arrive, to correct it or to try again.
        let link = self.link.downgrade();
        self.handoff.send_url_then(typed.trim(), move || {
            if let Some(l) = link.upgrade() {
                l.set_text("");
            }
        });
    }

    fn choose_files(&self) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Send to Phone");
        dialog.set_accept_label(Some("Send"));
        let window = self.ctx.front_window();
        let handoff = Rc::clone(&self.handoff);
        self.ctx.hub.for_this_phone().when(async move { dialog.open_multiple_future(window.as_ref()).await }, move |picked| {
            if let Ok(model) = picked {
                handoff.send_files(files_of(&model));
            }
        });
    }

    /// Fills in the link that is on this computer's clipboard (read locally, never logged).
    fn offer_copied_link(&self) {
        let Some(display) = gdk::Display::default() else { return };
        let link = self.link.downgrade();
        display.clipboard().read_text_async(None::<&gio::Cancellable>, move |r| {
            let (Ok(Some(t)), Some(l)) = (r, link.upgrade()) else { return };
            if l.text().is_empty() && policy::validated_url(t.trim()).is_some() {
                l.set_text(t.trim());
                l.select_region(0, -1);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_can_be_sent_once_there_is_one_and_nothing_else_is_on_its_way() {
        assert!(!can_send_link("", false));
        assert!(!can_send_link("  \n", false));
        assert!(can_send_link("https://example.com", false));
        assert!(!can_send_link("https://example.com", true));
    }
}
