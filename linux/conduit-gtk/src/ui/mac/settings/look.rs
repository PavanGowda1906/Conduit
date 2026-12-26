//! "Phone and appearance": where the phone is shown, its pane, light and dark, motion.

use super::{Group, Room};
use crate::design::mac::{self, phone_art, List, PhoneArt, PictureChoice, Row, Segmented, Tint};
use crate::mirror::place::{self, Buttons, Place, Side};
use crate::state::Changes;
use crate::theme::store::Appearance;
use crate::ui::mac::motion;
use crate::ui::now_playing::Style;
use crate::ui::Ctx;
use gtk::prelude::*;
use std::rc::Rc;

const PLACES: [Place; 3] = [Place::OnDemand, Place::Beside, Place::OwnWindow];
const SIDES: [Side; 2] = [Side::Left, Side::Right];
const BUTTONS: [Buttons; 2] = [Buttons::Hover, Buttons::Always];
const LOOKS: [Appearance; 3] = [Appearance::Light, Appearance::Dark, Appearance::System];

fn at<T: PartialEq>(all: &[T], v: T) -> usize {
    all.iter().position(|x| *x == v).unwrap_or(0)
}

/// Adds a row with a switch; a click anywhere on it turns it.
fn switch_row(list: &List, id: &str, title: &str, sub: &str, on: bool, run: impl Fn(bool) + 'static) -> gtk::Switch {
    let sw = mac::switch(on, title);
    sw.connect_active_notify(move |s| run(s.is_active()));
    let s = sw.downgrade();
    let r = Row::new(title).subtitle(sub).wrap().trailing(&sw).on_activate(move || {
        if let Some(s) = s.upgrade() {
            s.set_active(!s.is_active());
        }
    });
    // The switch is the stop for the keyboard.
    r.root.set_focusable(false);
    r.root.remove_css_class("go");
    r.root.set_widget_name(id);
    list.add(&r);
    sw
}

pub(super) fn build(ctx: &Ctx, room: &Rc<Room>, open: impl Fn(Group) + 'static) -> gtk::Box {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 20);
    let p = place::get(ctx);

    // ---- Where ----
    let part = mac::section("Where to show the phone");
    part.root.set_widget_name("phone_place");
    let choice = PictureChoice::new(
        &[
            ("Only when I open it", "The phone stays hidden until you click Show phone.", phone_art(PhoneArt::WhenOpened)),
            ("Beside the app", "The phone is always there, on every page.", phone_art(PhoneArt::Beside)),
            ("In its own window", "A window in the shape of your phone.", phone_art(PhoneArt::OwnWindow)),
        ],
        at(&PLACES, p.place),
    );
    let card = mac::card_padded(18);
    card.append(&choice.root);
    part.add(&card);
    if let Some(head) = part.title.parent().and_downcast::<gtk::Box>() {
        // With little room the hint is cut, not the head.
        part.title.set_ellipsize(gtk::pango::EllipsizeMode::None);
        let hint = mac::small("Always visible while you mirror");
        hint.set_ellipsize(gtk::pango::EllipsizeMode::End);
        head.append(&hint);
    }
    col.append(&part.root);
    let c = ctx.clone();
    choice.connect_changed(move |i| {
        if let Some(v) = PLACES.get(i).copied() {
            place::edit(&c, |p| p.place = v);
        }
    });

    // ---- Pane ----
    let part = mac::section("Phone pane");
    let list = List::new();
    let side = Segmented::new(&["Left", "Right"], at(&SIDES, p.side));
    let c = ctx.clone();
    side.connect_changed(move |i| {
        if let Some(v) = SIDES.get(i).copied() {
            place::edit(&c, |p| p.side = v);
        }
    });
    let r = Row::new("Side").trailing(&side.root);
    r.root.set_widget_name("pane_side");
    list.add(&r);
    let c = ctx.clone();
    let per_page = switch_row(
        &list,
        "pane_per_page",
        "Remember for each page",
        "For example, shown on Home and hidden in Files.",
        p.per_page,
        move |on| place::edit(&c, |p| p.per_page = on),
    );
    let buttons = Segmented::new(&["On hover", "Always"], at(&BUTTONS, p.buttons));
    let c = ctx.clone();
    buttons.connect_changed(move |i| {
        if let Some(v) = BUTTONS.get(i).copied() {
            place::edit(&c, |p| p.buttons = v);
        }
    });
    let r = Row::new("Phone buttons").subtitle("Back, Home, Recents, screenshot and record.").wrap().trailing(&buttons.root);
    r.root.set_widget_name("pane_buttons");
    room.add(&r.line);
    list.add(&r);
    let c = ctx.clone();
    let on_top =
        switch_row(&list, "pane_on_top", "Keep its own window on top", "", p.on_top, move |on| place::edit(&c, |p| p.on_top = on));
    part.add(&list.root);
    col.append(&part.root);

    // ---- Appearance ----
    let part = mac::section("Appearance");
    let list = List::new();
    let theme = crate::theme::install(ctx);
    let looks = Segmented::new(&["Light", "Dark", "Automatic"], at(&LOOKS, theme.appearance()));
    let t = Rc::clone(&theme);
    looks.connect_changed(move |i| {
        if let Some(a) = LOOKS.get(i).copied() {
            t.set_appearance(a);
        }
    });
    let r = Row::new("Appearance").trailing(&looks.root);
    r.root.set_widget_name("appearance");
    room.add(&r.line);
    list.add(&r);
    let players = Segmented::new(&Style::ALL.map(Style::title), at(&Style::ALL, Style::get(ctx)));
    let c = ctx.clone();
    players.connect_changed(move |i| {
        if let Some(s) = Style::ALL.get(i) {
            s.set(&c);
        }
    });
    let r = Row::new("Now Playing on Home").subtitle("The tall card needs a wide window.").wrap().trailing(&players.root);
    r.root.set_widget_name("home_player");
    room.add(&r.line);
    list.add(&r);
    let c = ctx.clone();
    let reduce = switch_row(&list, "reduce_motion", "Reduce motion", "", motion::reduced(&ctx.settings.borrow().extra), move |on| {
        motion::set_reduced(&c, on)
    });
    part.add(&list.root);
    col.append(&part.root);

    // ---- The other groups ----
    let part = mac::section("More settings");
    let list = List::new();
    let open = Rc::new(open);
    for g in Group::ALL.into_iter().filter(|g| *g != Group::Look) {
        let open = Rc::clone(&open);
        let i = mac::tinted(g.icon().0, 20, Tint::Muted);
        list.add(&Row::new(g.title()).subtitle(g.about()).leading(&i).chevron().on_activate(move || open(g)));
    }
    part.add(&list.root);
    col.append(&part.root);

    // ---- What changes elsewhere ----
    let weak = Rc::downgrade(&looks);
    let t = Rc::downgrade(&theme);
    theme.connect_changed(move || {
        if let (Some(l), Some(t)) = (weak.upgrade(), t.upgrade()) {
            l.select(at(&LOOKS, t.appearance()));
        }
    });
    let c = ctx.clone();
    let (choice, side, buttons) = (Rc::downgrade(&choice), Rc::downgrade(&side), Rc::downgrade(&buttons));
    let (per_page, on_top, reduce) = (per_page.downgrade(), on_top.downgrade(), reduce.downgrade());
    ctx.state.listen(move |_, ch| {
        if !ch.contains(Changes::SETTINGS) {
            return;
        }
        let p = place::get(&c);
        if let Some(w) = choice.upgrade() {
            w.select(at(&PLACES, p.place));
        }
        if let Some(w) = side.upgrade() {
            w.select(at(&SIDES, p.side));
        }
        if let Some(w) = buttons.upgrade() {
            w.select(at(&BUTTONS, p.buttons));
        }
        let reduced = motion::reduced(&c.settings.borrow().extra);
        for (w, on) in [(&per_page, p.per_page), (&on_top, p.on_top), (&reduce, reduced)] {
            if let Some(w) = w.upgrade() {
                w.set_active(on);
            }
        }
    });
    col
}
