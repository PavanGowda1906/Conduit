//! [`WindowButtons`]: minimise, maximise and close with plain icons. Which of them, and on which side, is
//! the desktop's choice (`gtk-decoration-layout`).

use super::icon::{ic, icon};
use crate::design::widgets::set_accessible_label;
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Where the desktop wants the window buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    /// It draws them itself or wants none.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Minimise,
    Maximise,
    Close,
}

/// The buttons a layout ("menu:minimize,maximize,close") has at its left and right end.
fn ends(layout: Option<&str>) -> (Vec<Press>, Vec<Press>) {
    let layout = layout.map_or("menu:minimize,maximize,close", str::trim);
    let (l, r) = layout.split_once(':').unwrap_or((layout, ""));
    let read = |s: &str| {
        s.split(',')
            .filter_map(|b| match b.trim() {
                "minimize" => Some(Press::Minimise),
                "maximize" => Some(Press::Maximise),
                "close" => Some(Press::Close),
                _ => None,
            })
            .collect()
    };
    (read(l), read(r))
}

/// The side with buttons; the right one if both have some.
pub fn side_for(layout: Option<&str>) -> Side {
    let (l, r) = ends(layout);
    match (l.is_empty(), r.is_empty()) {
        (_, false) => Side::Right,
        (false, true) => Side::Left,
        (true, true) => Side::None,
    }
}

/// GNOME's stock value reaches every desktop that reads GNOME's settings without having chosen it. Only
/// GNOME means it; elsewhere it stands for "nothing chosen".
fn chosen(layout: Option<String>, desktop: &str) -> Option<String> {
    let gnome = desktop.split(':').any(|d| d.eq_ignore_ascii_case("gnome"));
    layout.filter(|l| gnome || l.trim() != "appmenu:close")
}

fn layout() -> Option<String> {
    let set = gtk::Settings::default().and_then(|s| s.gtk_decoration_layout()).map(Into::into);
    chosen(set, &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
}

/// Every right-hand set, and who wants to know when one shows or hides.
#[derive(Default)]
struct Sets {
    right: RefCell<Vec<glib::WeakRef<gtk::Widget>>>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
    pending: Cell<bool>,
}

thread_local!(static SETS: Rc<Sets> = Rc::default());

/// Tells the listeners once the main loop is idle: a widget must not change others while it is mapped.
fn changed() {
    let sets = SETS.with(Rc::clone);
    if sets.pending.replace(true) {
        return;
    }
    glib::idle_add_local_once(move || {
        sets.pending.set(false);
        let fs: Vec<Rc<dyn Fn()>> = sets.listeners.borrow().clone();
        for f in fs {
            f();
        }
    });
}

pub struct WindowButtons {
    pub root: gtk::Widget,
}

impl WindowButtons {
    /// The buttons for the right end of a title bar.
    pub fn new() -> WindowButtons {
        let b = WindowButtons::at(true);
        SETS.with(|s| {
            let mut list = s.right.borrow_mut();
            list.retain(|w| w.upgrade().is_some());
            list.push(b.root.downgrade());
        });
        b.root.connect_map(|_| changed());
        b.root.connect_unmap(|_| changed());
        b
    }

    /// The buttons for the left end, for desktops that have them there.
    pub fn left() -> WindowButtons {
        WindowButtons::at(false)
    }

    fn at(right: bool) -> WindowButtons {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        root.add_css_class("mac-controls");
        root.set_valign(gtk::Align::Center);
        let weak = root.downgrade();
        let fill = move || {
            let Some(root) = weak.upgrade() else { return false };
            while let Some(c) = root.first_child() {
                root.remove(&c);
            }
            let (l, r) = ends(layout().as_deref());
            for p in if right { r } else { l } {
                root.append(&press(p));
            }
            true
        };
        fill();
        if let Some(s) = gtk::Settings::default() {
            let id = Rc::new(Cell::new(None::<glib::SignalHandlerId>));
            let slot = Rc::clone(&id);
            id.set(Some(s.connect_gtk_decoration_layout_notify(move |s| {
                if !fill() {
                    if let Some(id) = slot.take() {
                        s.disconnect(id);
                    }
                }
            })));
        }
        WindowButtons { root: root.upcast() }
    }

    /// Another right-hand set than `own` is on screen (the pane's header has one).
    pub(crate) fn shown_beside(own: &gtk::Widget) -> bool {
        SETS.with(|s| s.right.borrow().iter().filter_map(|w| w.upgrade()).any(|w| w != *own && w.is_mapped() && w.root() == own.root()))
    }

    /// Runs `f` when a right-hand set shows or hides.
    pub(crate) fn connect_shown(f: impl Fn() + 'static) {
        SETS.with(|s| s.listeners.borrow_mut().push(Rc::new(f)));
    }

    /// Runs `f` with the side the desktop wants, now and when that changes.
    pub fn follow_side(f: impl Fn(Side) + 'static) {
        f(side_for(layout().as_deref()));
        if let Some(s) = gtk::Settings::default() {
            s.connect_gtk_decoration_layout_notify(move |_| f(side_for(layout().as_deref())));
        }
    }
}

impl Default for WindowButtons {
    fn default() -> WindowButtons {
        WindowButtons::new()
    }
}

fn press(p: Press) -> gtk::Button {
    let (path, label) = match p {
        Press::Minimise => (ic::MINUS, "Minimise"),
        Press::Maximise => (ic::SQUARE, "Maximise"),
        Press::Close => (ic::CLOSE, "Close"),
    };
    let b = gtk::Button::new();
    b.set_child(Some(&icon(path, 18).weight(1.7)));
    // Not a stop of the Tab key: Ctrl+W and the desktop's own keys do the same.
    b.set_focusable(false);
    set_accessible_label(&b, label, true);
    b.connect_clicked(move |b| {
        let Some(w) = b.root().and_downcast::<gtk::Window>() else { return };
        match p {
            Press::Close => w.close(),
            Press::Minimise => w.minimize(),
            Press::Maximise if w.is_fullscreen() => w.unfullscreen(),
            Press::Maximise => w.set_maximized(!w.is_maximized()),
        }
    });
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_decides_which_and_where() {
        assert_eq!(side_for(None), Side::Right);
        assert_eq!(side_for(Some("menu:minimize,maximize,close")), Side::Right);
        assert_eq!(side_for(Some("close,minimize,maximize:")), Side::Left);
        assert_eq!(side_for(Some(":")), Side::None);
        assert_eq!(side_for(Some("menu")), Side::None);
        assert_eq!(ends(Some("appmenu:close")), (vec![], vec![Press::Close]));
        let stock = || Some("appmenu:close".to_owned());
        assert_eq!(chosen(stock(), "ubuntu:GNOME"), stock());
        assert_eq!(chosen(stock(), "Hyprland"), None);
        assert_eq!(chosen(Some(":".into()), "sway"), Some(":".into()));
        assert_eq!(ends(None).1, [Press::Minimise, Press::Maximise, Press::Close]);
    }
}
