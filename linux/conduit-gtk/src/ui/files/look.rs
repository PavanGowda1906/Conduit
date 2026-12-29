//! Quick Look (Space, or the menu of a file): a picture or the start of a text file, large, without
//! opening another app. What can't be shown here says so beside its facts, with Open.
//!
//! The file is read into memory only and forgotten when the view closes; nothing is written to disk.

use crate::design::widgets::pixel::{PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::ui::alerts::one_phone;
use crate::ui::phonefs::preview::{facts_of, preview_kind, read_preview, Preview, PreviewKind, MAX_PICTURE, MAX_TEXT};
use crate::ui::phonefs::thumbs::{sample_picture, ThumbKey, ThumbSlot, THUMB_TILE_PX};
use crate::ui::phonefs::{glyph_name, Ops, SPINNER_DELAY};
use adw::prelude::*;
use conduit_ffi::FileItem;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Why there is no more to see than the facts (pure).
fn why_not(i: &FileItem) -> &'static str {
    if i.size == 0 {
        "This file is empty."
    } else if i.mime.starts_with("image/") && i.mime != "image/svg+xml" && i.size > MAX_PICTURE {
        "Too large for the quick look. Open it to see it in full."
    } else if i.mime.starts_with("text/") && i.size > MAX_TEXT {
        "Too large for the quick look. Open it to read it."
    } else {
        "Can't be previewed here. Open it in its app."
    }
}

struct Look {
    key: Option<ThumbKey>,
    picture: gtk::Picture,
    /// The real picture is on screen: a late thumbnail must not replace it.
    sharp: Cell<bool>,
    words: gtk::Label,
    more: gtk::Label,
    note: gtk::Label,
    spinner: gtk::Spinner,
    task: RefCell<Option<tokio::task::AbortHandle>>,
    open: Cell<bool>,
}

impl ThumbSlot for Look {
    fn key(&self) -> Option<ThumbKey> {
        self.key.clone()
    }

    fn set_thumb(&self, t: Option<&gdk::Texture>) {
        if !self.sharp.get() && t.is_some() {
            self.picture.set_paintable(t);
            self.picture.set_visible(true);
        }
    }
}

/// Shows `item`; `None` when the phone can't be asked for it now.
pub fn present(ops: &Rc<Ops>, item: &FileItem) -> Option<adw::Dialog> {
    if item.is_dir || !(ops.demo || ops.ready()) {
        return None;
    }
    let kind = preview_kind(item);
    let key = ThumbKey::of(item, THUMB_TILE_PX);

    let dialog = adw::Dialog::new();
    dialog.set_title(&item.name);
    dialog.add_css_class("cg-phones-dialog");
    let (w, h) = match kind {
        PreviewKind::Picture => (880, 680),
        PreviewKind::Text => (720, 640),
        PreviewKind::Facts => (440, if key.is_some() { 440 } else { 320 }),
    };
    dialog.set_content_width(w);
    dialog.set_content_height(h);
    let head = adw::HeaderBar::new();
    head.set_title_widget(Some(&adw::WindowTitle::new(&item.name, &facts_of(item, ops.now()))));
    let bar = adw::ToolbarView::new();
    bar.set_top_bar_style(adw::ToolbarStyle::Flat);
    bar.add_top_bar(&head);

    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_vexpand(true);
    picture.set_visible(false);
    set_accessible_label(&picture, &item.name, false);
    let words = text("", &["cg-body", "cg-ink", "fl-look-words"]);
    words.set_yalign(0.0);
    words.set_wrap(true);
    words.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    words.set_selectable(true);
    // The whole view has the keyboard, so that Space closes it.
    words.set_can_focus(false);
    let more = text("Only the start is shown here. Open the file to read all of it.", &["cg-caption", "cg-ink-muted"]);
    more.set_visible(false);
    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    page.append(&words);
    page.append(&more);
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&page).build();
    scroll.set_visible(kind == PreviewKind::Text);

    let glyph = crate::design::icon(glyph_name(item), 72, false);
    glyph.add_css_class("cg-ink-faint");
    glyph.set_vexpand(true);
    glyph.set_visible(kind == PreviewKind::Facts && key.is_none());
    let note = text("", &["cg-body", "cg-ink-muted"]);
    note.set_wrap(true);
    note.set_justify(gtk::Justification::Center);
    note.set_halign(gtk::Align::Center);
    note.set_visible(false);
    let spinner = gtk::Spinner::new();
    spinner.set_halign(gtk::Align::Center);
    spinner.set_valign(gtk::Align::Center);
    spinner.set_size_request(28, 28);
    spinner.set_can_target(false);

    let foot = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    foot.set_halign(gtk::Align::Center);
    let open = PillButton::new("open_in_new", "Open", Role::Primary).button;
    let save = PillButton::new("download", "Download", Role::Tonal).button;
    foot.append(&open);
    foot.append(&save);

    let col = gtk::Box::new(gtk::Orientation::Vertical, 14);
    for side in [gtk::Box::set_margin_start, gtk::Box::set_margin_end, gtk::Box::set_margin_bottom] {
        side(&col, 20);
    }
    for part in [picture.upcast_ref::<gtk::Widget>(), scroll.upcast_ref(), glyph.upcast_ref(), note.upcast_ref(), foot.upcast_ref()] {
        col.append(part);
    }
    let over = gtk::Overlay::new();
    over.set_child(Some(&col));
    over.add_overlay(&spinner);
    over.set_focusable(true);
    bar.set_content(Some(&over));
    dialog.set_child(Some(&bar));

    let look = Rc::new(Look {
        key: key.clone(),
        picture,
        sharp: Cell::new(false),
        words,
        more,
        note,
        spinner,
        task: RefCell::new(None),
        open: Cell::new(true),
    });

    let act = |b: &gtk::Button, f: fn(&Rc<Ops>, FileItem)| {
        let (ops, item, d) = (Rc::clone(ops), item.clone(), dialog.downgrade());
        b.connect_clicked(move |_| {
            f(&ops, item.clone());
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    };
    act(&open, |ops, i| ops.open_file(&i));
    act(&save, |ops, i| ops.download(vec![i]));

    // Escape is the dialog's own. A button that the keyboard walked to keeps its Space.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let d = dialog.downgrade();
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(d) = d.upgrade().filter(|_| key == gdk::Key::space && plain(state)) else { return glib::Propagation::Proceed };
        if d.focus().is_some_and(|f| f.is::<gtk::Button>()) {
            return glib::Propagation::Proceed;
        }
        d.close();
        glib::Propagation::Stop
    });
    dialog.add_controller(keys);
    let held = Rc::clone(&look);
    dialog.connect_closed(move |_| held.close());
    one_phone(&ops.ctx, &dialog);

    if let Some(k) = key {
        ops.thumbs.want(k, &look);
    }
    if kind == PreviewKind::Facts {
        look.say(why_not(item));
    } else {
        look.read(ops, item, kind);
    }
    dialog.set_focus(Some(&over));
    dialog.present(ops.ctx.window().as_ref());
    Some(dialog)
}

/// No Control, Alt or Shift is held.
pub fn plain(state: gdk::ModifierType) -> bool {
    (state & gtk::accelerator_get_default_mod_mask()).is_empty()
}

impl Look {
    fn read(self: &Rc<Self>, ops: &Rc<Ops>, item: &FileItem, kind: PreviewKind) {
        if ops.demo {
            return self.land(if kind == PreviewKind::Text {
                Preview::Text("Sample text file\n\nThe start of a text file is shown here, so there is no need to open it.\n".into(), true)
            } else {
                Preview::Picture(sample_picture(&item.path, 960, 720))
            });
        }
        let Some(client) = ops.ctx.hub.client() else { return self.say("The phone isn't connected right now") };
        let task = ops.ctx.hub.runtime().spawn(read_preview(client, item.clone()));
        self.task.replace(Some(task.abort_handle()));
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(SPINNER_DELAY, move || {
            if let Some(l) = weak.upgrade().filter(|l| l.open.get() && l.task.borrow().is_some()) {
                l.spinner.set_spinning(true);
            }
        });
        let (weak, phone) = (Rc::downgrade(self), ops.ctx.hub.for_this_phone());
        glib::spawn_future_local(async move {
            let got = task.await;
            let Some(l) = weak.upgrade().filter(|l| l.open.get() && phone.is_current()) else { return };
            l.task.replace(None);
            l.spinner.set_spinning(false);
            match got {
                Ok(Ok(p)) => l.land(p),
                Ok(Err(why)) => l.say(&why),
                Err(_) => l.say("This file couldn't be read"),
            }
        });
    }

    fn land(&self, p: Preview) {
        match p {
            Preview::Picture(t) => {
                self.sharp.set(true);
                self.picture.set_paintable(Some(&t));
                self.picture.set_visible(true);
            }
            Preview::Text(s, more) => {
                self.words.set_text(&s);
                self.more.set_visible(more);
            }
        }
    }

    fn say(&self, why: &str) {
        self.note.set_text(why);
        self.note.set_visible(true);
    }

    /// Nothing of the file stays in memory.
    fn close(&self) {
        self.open.set(false);
        if let Some(t) = self.task.take() {
            t.abort();
        }
        self.sharp.set(true);
        self.picture.set_paintable(gdk::Paintable::NONE);
        self.words.set_text("");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_has_no_preview_says_why() {
        let file = |mime: &str, size| FileItem { path: "/a".into(), name: "a".into(), is_dir: false, size, mtime_ms: 0, mime: mime.into() };
        assert_eq!(why_not(&file("image/jpeg", 0)), "This file is empty.");
        assert!(why_not(&file("image/jpeg", MAX_PICTURE + 1)).starts_with("Too large"));
        assert!(why_not(&file("text/plain", MAX_TEXT + 1)).starts_with("Too large"));
        assert!(why_not(&file("video/mp4", 9)).starts_with("Can't be previewed"));
        assert!(why_not(&file("image/svg+xml", MAX_PICTURE + 1)).starts_with("Can't be previewed"));
    }
}
