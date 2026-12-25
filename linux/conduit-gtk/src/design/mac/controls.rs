//! Buttons, choices, fields, menus and dialogs.

use super::icon::{ic, icon, Icon};
use crate::design::widgets::{set_accessible_label, text};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

// ---- Text ----------------------------------------------------------------------------------------

/// 13.5 px.
pub fn value(s: &str) -> gtk::Label {
    text(s, &["mac-text"])
}

/// 13.5 px semibold.
pub fn strong(s: &str) -> gtk::Label {
    text(s, &["mac-strong"])
}

/// 12.5 px, grey.
pub fn small(s: &str) -> gtk::Label {
    text(s, &["mac-small"])
}

/// 13.5 px, grey.
pub fn muted(s: &str) -> gtk::Label {
    text(s, &["mac-text", "mac-mut"])
}

/// 20 px, for the one name on a card.
pub fn title(s: &str) -> gtk::Label {
    text(s, &["mac-name"])
}

/// Lets a label wrap.
pub fn wrapped(l: gtk::Label) -> gtk::Label {
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

// ---- Buttons ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Normal,
    /// The one main action, blue.
    Primary,
    /// Red text.
    Destructive,
    /// Red button: the last step of something that cannot be undone.
    DestructivePrimary,
}

/// A capsule button, 40 high.
pub fn button(label: &str, path: Option<&'static str>, kind: Kind) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("mac-btn");
    match kind {
        Kind::Normal => {}
        Kind::Primary => b.add_css_class("primary"),
        Kind::Destructive => b.add_css_class("destructive"),
        Kind::DestructivePrimary => {
            b.add_css_class("destructive");
            b.add_css_class("primary");
        }
    }
    b.set_valign(gtk::Align::Center);
    set_button(&b, label, path);
    b
}

pub fn primary(label: &str, path: Option<&'static str>) -> gtk::Button {
    button(label, path, Kind::Primary)
}

pub fn destructive(label: &str) -> gtk::Button {
    button(label, None, Kind::Destructive)
}

/// Changes a [`button`]'s label and icon. No work when the label is the same.
pub fn set_button(b: &gtk::Button, label: &str, path: Option<&'static str>) {
    let row = b.child().and_downcast::<gtk::Box>();
    let old = row.as_ref().and_then(|r| r.last_child()).and_downcast::<gtk::Label>();
    if let (Some(l), Some(r)) = (&old, &row) {
        let had = r.first_child().and_downcast::<Icon>();
        if had.is_some() == path.is_some() {
            if let (Some(i), Some(p)) = (had, path) {
                i.set_path(p);
            }
            if l.text() != label {
                l.set_text(label);
            }
            return;
        }
    }
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_halign(gtk::Align::Center);
    if let Some(p) = path {
        row.append(&icon(p, 18));
    }
    let l = gtk::Label::new(Some(label));
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    row.append(&l);
    b.set_child(Some(&row));
}

/// A round button with only an icon; `label` is its tooltip and name. 32 px.
pub fn icon_button(path: &'static str, label: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_child(Some(&icon(path, 18).weight(1.7)));
    b.add_css_class("mac-ib");
    b.add_css_class("small");
    b.set_valign(gtk::Align::Center);
    set_accessible_label(&b, label, true);
    b
}

/// A blue text link.
pub fn link(label: &str) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.add_css_class("mac-link");
    b.set_valign(gtk::Align::Center);
    b
}

// ---- Choices ----------------------------------------------------------------------------------------

/// Who wants to know about a choice. The widgets own it, so it must not own them.
#[derive(Default)]
pub(super) struct Listeners {
    list: RefCell<Vec<Rc<dyn Fn(usize)>>>,
    quiet: Cell<bool>,
}

impl Listeners {
    pub(super) fn add(&self, f: impl Fn(usize) + 'static) {
        self.list.borrow_mut().push(Rc::new(f));
    }

    pub(super) fn tell(&self, i: usize) {
        if self.quiet.get() {
            return;
        }
        let fs: Vec<Rc<dyn Fn(usize)>> = self.list.borrow().clone();
        for f in fs {
            f(i);
        }
    }
}

/// Two to five words side by side, one of them chosen. Left and right change it. It works as long as
/// its `root` lives; keep the `Rc` only to change it.
pub struct Segmented {
    pub root: gtk::Box,
    buttons: Vec<gtk::ToggleButton>,
    changed: Rc<Listeners>,
}

impl Segmented {
    pub fn new(names: &[&str], selected: usize) -> Rc<Segmented> {
        let root = gtk::Box::builder().accessible_role(gtk::AccessibleRole::RadioGroup).build();
        root.add_css_class("mac-seg");
        root.set_valign(gtk::Align::Center);
        let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
        for (i, n) in names.iter().enumerate() {
            let l = gtk::Label::new(Some(n));
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let b = gtk::ToggleButton::builder().child(&l).accessible_role(gtk::AccessibleRole::Radio).build();
            set_accessible_label(&b, n, false);
            b.set_group(buttons.first());
            b.set_active(i == selected);
            root.append(&b);
            buttons.push(b);
        }
        let changed: Rc<Listeners> = Rc::default();
        for (i, b) in buttons.iter().enumerate() {
            let changed = Rc::clone(&changed);
            b.connect_toggled(move |b| {
                if b.is_active() {
                    changed.tell(i);
                }
            });
        }
        Rc::new(Segmented { root, buttons, changed })
    }

    /// All segments share the full width.
    pub fn stretch(self: Rc<Self>) -> Rc<Self> {
        self.root.set_homogeneous(true);
        for b in &self.buttons {
            b.set_hexpand(true);
        }
        self
    }

    pub fn selected(&self) -> usize {
        self.buttons.iter().position(|b| b.is_active()).unwrap_or(0)
    }

    /// Chooses without telling the listeners.
    pub fn select(&self, i: usize) {
        if let Some(b) = self.buttons.get(i).filter(|b| !b.is_active()) {
            self.changed.quiet.set(true);
            b.set_active(true);
            self.changed.quiet.set(false);
        }
    }

    pub fn set_sensitive(&self, i: usize, on: bool) {
        if let Some(b) = self.buttons.get(i) {
            b.set_sensitive(on);
        }
    }

    /// Runs when the user chooses.
    pub fn connect_changed(&self, f: impl Fn(usize) + 'static) {
        self.changed.add(f);
    }
}

/// A switch, 42 x 24; `label` names it for screen readers.
pub fn switch(on: bool, label: &str) -> gtk::Switch {
    let s = gtk::Switch::builder().active(on).valign(gtk::Align::Center).halign(gtk::Align::Center).build();
    s.add_css_class("mac-switch");
    set_accessible_label(&s, label, false);
    s
}

/// A slider between two words ("Quiet", "Loud"), 0 to 1.
#[derive(Clone)]
pub struct Slider {
    pub root: gtk::Box,
    pub scale: gtk::Scale,
}

impl Slider {
    pub fn new(label: &str, low: &str, high: &str, value: f64) -> Slider {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        root.set_valign(gtk::Align::Center);
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.05);
        scale.add_css_class("mac-slider");
        scale.set_draw_value(false);
        scale.set_value(value);
        scale.set_size_request(120, -1);
        scale.set_hexpand(true);
        set_accessible_label(&scale, label, false);
        if !low.is_empty() {
            root.append(&small(low));
        }
        root.append(&scale);
        if !high.is_empty() {
            root.append(&small(high));
        }
        Slider { root, scale }
    }

    /// The slider of the pictures: 220 px between the words.
    pub fn fixed(self, w: i32) -> Slider {
        self.scale.set_size_request(w, -1);
        self.scale.set_hexpand(false);
        self
    }

    pub fn connect_changed(&self, f: impl Fn(f64) + 'static) {
        self.scale.connect_value_changed(move |s| f(s.value()));
    }
}

// ---- Fields ------------------------------------------------------------------------------------------

/// A search field for the toolbar or above a list.
pub fn search_field(placeholder: &str) -> gtk::SearchEntry {
    let e = gtk::SearchEntry::new();
    e.add_css_class("mac-search");
    e.set_placeholder_text(Some(placeholder));
    e.set_valign(gtk::Align::Center);
    set_accessible_label(&e, placeholder, false);
    e
}

pub fn text_field(placeholder: &str) -> gtk::Entry {
    let e = gtk::Entry::new();
    e.add_css_class("mac-field");
    e.set_placeholder_text(Some(placeholder));
    e.set_valign(gtk::Align::Center);
    set_accessible_label(&e, placeholder, false);
    e
}

// ---- Popovers and menus ---------------------------------------------------------------------------------

/// A popover with a child, without an arrow.
pub fn popover(child: &impl IsA<gtk::Widget>) -> gtk::Popover {
    let p = gtk::Popover::new();
    p.add_css_class("mac-pop");
    p.set_has_arrow(false);
    p.set_child(Some(child));
    p
}

/// The same under a toolbar button.
pub fn tool_popover(child: &impl IsA<gtk::Widget>) -> gtk::Popover {
    let p = popover(child);
    p.set_position(gtk::PositionType::Bottom);
    p.set_offset(0, 6);
    p
}

/// One entry of a [`menu`].
#[derive(Clone)]
pub enum MenuItem {
    Item { label: String, icon: Option<&'static str>, enabled: bool, checked: bool, destructive: bool, run: Rc<dyn Fn()> },
    Separator,
}

impl MenuItem {
    pub fn new(label: &str, icon: Option<&'static str>, run: impl Fn() + 'static) -> MenuItem {
        MenuItem::Item { label: label.to_owned(), icon, enabled: true, checked: false, destructive: false, run: Rc::new(run) }
    }

    pub fn enabled(mut self, on: bool) -> MenuItem {
        if let MenuItem::Item { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }

    pub fn checked(mut self, on: bool) -> MenuItem {
        if let MenuItem::Item { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    pub fn destructive(mut self) -> MenuItem {
        if let MenuItem::Item { destructive, .. } = &mut self {
            *destructive = true;
        }
        self
    }
}

/// Fills `p` with a menu (again, whenever its entries change).
pub fn menu(p: &gtk::Popover, items: &[MenuItem]) {
    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).accessible_role(gtk::AccessibleRole::Menu).build();
    for i in items {
        match i {
            MenuItem::Separator => {
                let s = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                s.add_css_class("mac-sep");
                col.append(&s);
            }
            MenuItem::Item { label, icon: path, enabled, checked, destructive, run } => {
                let b = gtk::Button::builder().accessible_role(gtk::AccessibleRole::MenuItem).build();
                b.add_css_class("mac-item");
                if *destructive {
                    b.add_css_class("destructive");
                }
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
                if let Some(path) = path {
                    row.append(&icon(path, 16));
                }
                let l = text(label, &[]);
                l.set_hexpand(true);
                row.append(&l);
                if *checked {
                    row.append(&icon(ic::CHECK, 14).weight(2.4));
                }
                b.set_child(Some(&row));
                b.set_sensitive(*enabled);
                let (run, p) = (Rc::clone(run), p.downgrade());
                b.connect_clicked(move |_| {
                    if let Some(p) = p.upgrade() {
                        p.popdown();
                    }
                    run();
                });
                col.append(&b);
            }
        }
    }
    p.set_child(Some(&col));
}

/// A popover holding a [`menu`]. For a context menu: `set_parent`, `set_pointing_to`, `popup`, and
/// `unparent` when its owner goes away.
pub fn menu_popover(items: &[MenuItem]) -> gtk::Popover {
    let p = gtk::Popover::new();
    p.add_css_class("mac-pop");
    p.add_css_class("menu");
    p.set_has_arrow(false);
    menu(&p, items);
    p
}

// ---- Dialogs ------------------------------------------------------------------------------------------------

/// A sheet over the window: title, `child`, a row of buttons at the bottom right (main action last).
/// Present it with `present(Some(&window))`; Escape closes it.
pub fn dialog(heading: &str, child: &impl IsA<gtk::Widget>, buttons: &[gtk::Button]) -> adw::Dialog {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 16);
    col.set_margin_top(20);
    col.set_margin_bottom(20);
    col.set_margin_start(22);
    col.set_margin_end(22);
    col.append(&heading_label(heading, "mac-dialog-title"));
    child.as_ref().set_vexpand(true);
    col.append(child);
    if !buttons.is_empty() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_halign(gtk::Align::End);
        for b in buttons {
            row.append(b);
        }
        col.append(&row);
    }
    let d = adw::Dialog::builder().title(heading).content_width(460).child(&col).build();
    d.add_css_class("mac-dialog");
    d
}

/// A label that screen readers know as a heading.
pub(super) fn heading_label(s: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(s).xalign(0.0).accessible_role(gtk::AccessibleRole::Heading).build();
    l.add_css_class(class);
    l
}

/// Asks before something that cannot be undone. `run` runs only when the user agrees.
pub fn confirm(over: &impl IsA<gtk::Widget>, heading: &str, body: &str, action: &str, destructive: bool, run: impl Fn() + 'static) {
    let l = wrapped(muted(body));
    let kind = if destructive { Kind::DestructivePrimary } else { Kind::Primary };
    let (cancel, go) = (button("Cancel", None, Kind::Normal), button(action, None, kind));
    let d = dialog(heading, &l, &[cancel.clone(), go.clone()]);
    d.set_content_width(400);
    let weak: glib::WeakRef<adw::Dialog> = d.downgrade();
    let w = weak.clone();
    cancel.connect_clicked(move |_| {
        if let Some(d) = w.upgrade() {
            d.close();
        }
    });
    go.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.close();
        }
        run();
    });
    d.set_default_widget(Some(&go));
    d.set_focus(Some(if destructive { &cancel } else { &go }));
    d.present(Some(over));
}
