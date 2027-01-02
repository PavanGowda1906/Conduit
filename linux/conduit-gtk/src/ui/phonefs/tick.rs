//! The circle that selects a file with no key held, in the rows and tiles of both looks. Each look dresses it
//! (`fl-tick`); what it does is here.

use crate::design::widgets::pixel::toggle_class;
use crate::design::widgets::set_accessible_label;
use gtk::{gdk, prelude::*};
use std::rc::Rc;

/// A check button, so that screen readers and the keyboard know it for what it is.
pub(crate) fn new() -> gtk::CheckButton {
    let tick = gtk::CheckButton::new();
    tick.add_css_class("fl-tick");
    tick.set_halign(gtk::Align::Start);
    tick.set_valign(gtk::Align::Center);
    // A click gives the keyboard to the file, not to the circle.
    tick.set_focus_on_click(false);
    tick
}

/// The one at the corner of a tile's picture, which its look hides until it is needed ([`show_all`]).
pub(crate) fn on_picture() -> gtk::CheckButton {
    let tick = new();
    tick.set_valign(gtk::Align::Start);
    tick
}

/// Says whose circle it is.
pub(crate) fn name(tick: &gtk::CheckButton, file: &str) {
    set_accessible_label(tick, &format!("Select {file}"), false);
}

/// Every tile shows its circle, not only the one under the pointer.
pub(crate) fn show_all(grid: &gtk::GridView, on: bool) {
    toggle_class(grid, "fl-picking", on);
}

/// Ties a circle to its cell, once for the cell's whole life: the list says what is selected, so a cell that got
/// another file is right at once.
pub(crate) fn follow(tick: &gtk::CheckButton, li: &gtk::ListItem, files: &gtk::MultiSelection) {
    li.bind_property("selected", tick, "active").sync_create().build();
    tick.bind_property("active", tick, "tooltip-text")
        .transform_to(|_, on: bool| Some(if on { "Take it out of the selection" } else { "Select" }))
        .sync_create()
        .build();

    let (cell, files) = (li.downgrade(), files.clone());
    let press = Rc::new(move |tick: &gtk::CheckButton, extend: bool| {
        if let Some(li) = cell.upgrade() {
            pick(tick, li.position(), &files, extend);
            tick.set_active(li.is_selected());
        }
    });

    // Space, Enter and screen readers turn the circle itself; when the list turned it there is nothing to do.
    let (cell, f) = (li.downgrade(), Rc::clone(&press));
    tick.connect_toggled(move |t| {
        if cell.upgrade().is_some_and(|li| li.is_selected() != t.is_active()) {
            f(t, false);
        }
    });

    // Taken when the button goes down, GTK's own buttons wait until it is let go: so the row is not selected alone,
    // a second click opens nothing, and no drag starts here. This also stops the check button's own click.
    let click = gtk::GestureClick::new();
    click.connect_pressed(|g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
    });
    let cell = li.downgrade();
    click.connect_released(move |g, _, x, y| {
        let Some(t) = g.widget().and_downcast::<gtk::CheckButton>().filter(|t| t.contains(x, y)) else { return };
        press(&t, g.current_event_state().contains(gdk::ModifierType::SHIFT_MASK));
        // As after a click on the file: Delete, F2 and the arrow keys go on from it.
        if let Some(row) = cell.upgrade().and_then(|li| li.child()).and_then(|c| c.parent()) {
            row.grab_focus();
        }
    });
    tick.add_controller(click);
}

/// Adds the file at `at` to the selection or takes it out; with `extend` adds all from the last one up to it. The list
/// does it itself, so that a click on a row, the keys and the circles agree which one was the last.
fn pick(tick: &gtk::CheckButton, at: u32, files: &gtk::MultiSelection, extend: bool) {
    let before = files.selection().copy();
    let ask = |extend: bool| {
        let _ = tick.activate_action("listitem.select", Some(&(true, extend).to_variant()));
    };
    ask(extend);
    // When the last one was taken out, the list takes out all up to this one as well. Then only this one is added.
    if extend && !files.is_selected(at) {
        before.remove(at);
        files.set_selection(&before, &gtk::Bitset::new_range(0, files.n_items()));
        ask(false);
    }
}
