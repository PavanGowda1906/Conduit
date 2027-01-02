//! Mute, keypad, speaker and hold on Home's call card (`CallButtonRow` in `UI/Toasts/CallPanelView.swift` on the Mac):
//! only what the phone says it can do with this call.

use crate::design::widgets::pixel::{toggle_class, PillButton, Role};
use crate::design::widgets::set_accessible_label;
use crate::ui::settings::wrap_label;
use crate::toasts::{speaker_switches_to, CallCommand};
use conduit_ffi::{CallControlsInfo, CallRoute};
use conduit_scrcpy::shell::call_handover;
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

const KEYS: [char; 12] = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '*', '0', '#'];
const PLACES: [(CallRoute, &str, &str); 4] = [
    (CallRoute::Earpiece, "smartphone", "Phone"),
    (CallRoute::Bluetooth, "bluetooth", "Bluetooth"),
    (CallRoute::Headset, "headphones", "Headset"),
    (CallRoute::Speaker, "volume_up", "Speaker"),
];

pub struct CallButtons {
    pub root: gtk::Box,
    mute: PillButton,
    keypad: PillButton,
    places: Vec<PillButton>,
    hold: PillButton,
    more: PillButton,
    keys: gtk::Revealer,
    /// What "More" means, and the click that allows it.
    question: gtk::Box,
    status: gtk::Label,
    shown: RefCell<Option<CallControlsInfo>>,
}

impl CallButtons {
    pub fn new(send: impl Fn(CallCommand) + 'static, allow_more: impl Fn(&Rc<CallButtons>) + 'static) -> Rc<CallButtons> {
        let pill = |symbol: &str, label: &str| PillButton::new(symbol, label, Role::Surface);
        let status = wrap_label("", &["cg-caption", "cg-ink-muted"]);
        status.set_visible(false);
        let question = gtk::Box::new(gtk::Orientation::Vertical, 10);
        question.append(&wrap_label(&format!("{} {}", call_handover::WHEN_OFF, call_handover::TAKE_BACK), &["cg-caption", "cg-ink-muted"]));
        let answers = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let allow = PillButton::new("", "Allow", Role::Primary).button;
        let not_now = PillButton::new("", "Not now", Role::Surface).button;
        answers.append(&allow);
        answers.append(&not_now);
        question.append(&answers);
        question.set_visible(false);
        let b = Rc::new(CallButtons {
            root: gtk::Box::new(gtk::Orientation::Vertical, 10),
            mute: pill("mic", "Mute"),
            keypad: pill("dialpad", "Keypad"),
            places: PLACES.map(|(_, symbol, label)| pill(symbol, label)).into(),
            hold: pill("pause", "Hold"),
            more: pill("more_horiz", "More"),
            keys: gtk::Revealer::new(),
            question,
            status,
            shown: RefCell::default(),
        });
        let line = flow([&b.mute, &b.keypad].into_iter().chain(&b.places).chain([&b.hold, &b.more]));
        let send = Rc::new(send);
        let pad = gtk::Grid::builder().column_spacing(8).row_spacing(8).column_homogeneous(true).halign(gtk::Align::Start).build();
        for (i, key) in (0..).zip(KEYS) {
            let k = PillButton::new("", &key.to_string(), Role::Surface).button;
            k.set_size_request(72, -1);
            let send = Rc::clone(&send);
            k.connect_clicked(move |_| send(CallCommand::Key(key)));
            pad.attach(&k, i % 3, i / 3, 1, 1);
        }
        b.keys.set_child(Some(&pad));
        b.keys.set_visible(false);
        b.keys.connect_child_revealed_notify(|r| r.set_visible(r.reveals_child()));
        b.root.append(&line);
        b.root.append(&b.keys);
        b.root.append(&b.question);
        b.root.append(&b.status);

        b.on_click(&b.mute, &send, |c| Some(CallCommand::Mute(!c.is_muted)));
        b.on_click(&b.hold, &send, |c| Some(CallCommand::Hold(!c.is_on_hold)));
        for (p, (to, ..)) in b.places.iter().zip(PLACES) {
            // One button for two places goes to the other one.
            b.on_click(p, &send, move |c| Some(CallCommand::Route(speaker_switches_to(c).unwrap_or(to))));
        }
        let weak = Rc::downgrade(&b);
        b.keypad.button.connect_clicked(move |_| {
            if let Some(b) = weak.upgrade() {
                let open = !b.keys.reveals_child();
                if open {
                    b.keys.set_visible(true);
                }
                b.keys.set_reveal_child(open);
                b.draw();
            }
        });
        let weak = Rc::downgrade(&b);
        b.more.button.connect_clicked(move |_| {
            if let Some(b) = weak.upgrade() {
                b.say("");
                b.question.set_visible(!b.question.get_visible());
                b.draw();
            }
        });
        let weak = Rc::downgrade(&b);
        allow.connect_clicked(move |_| {
            if let Some(b) = weak.upgrade() {
                b.question.set_visible(false);
                b.draw();
                allow_more(&b);
            }
        });
        let weak = Rc::downgrade(&b);
        not_now.connect_clicked(move |_| {
            if let Some(b) = weak.upgrade() {
                b.question.set_visible(false);
                b.draw();
            }
        });
        b.draw();
        b
    }

    fn on_click(self: &Rc<Self>, p: &PillButton, send: &Rc<impl Fn(CallCommand) + 'static>, what: impl Fn(&CallControlsInfo) -> Option<CallCommand> + 'static) {
        let (weak, send) = (Rc::downgrade(self), Rc::clone(send));
        p.button.connect_clicked(move |_| {
            let command = weak.upgrade().and_then(|b| b.shown.borrow().as_ref().and_then(&what));
            if let Some(c) = command {
                send(c);
            }
        });
    }

    /// `None`: no call is up, or the phone app is older.
    pub fn show(&self, controls: Option<&CallControlsInfo>) {
        if controls.is_none() {
            self.say("");
            self.question.set_visible(false);
            self.keys.set_reveal_child(false);
            self.keys.set_visible(false);
        }
        self.shown.replace(controls.cloned());
        self.draw();
    }

    pub fn say(&self, words: &str) {
        self.status.set_text(words);
        self.status.set_visible(!words.is_empty());
    }

    fn draw(&self) {
        let shown = self.shown.borrow();
        self.root.set_visible(shown.is_some());
        let Some(c) = shown.as_ref() else { return };
        set(&self.mute, c.can_mute, if c.is_muted { "mic_off" } else { "mic" }, "Mute", c.is_muted);
        set(&self.keypad, c.can_keypad, "dialpad", "Keypad", self.keys.reveals_child());
        let two = speaker_switches_to(c).is_some();
        for (p, (place, symbol, label)) in self.places.iter().zip(PLACES) {
            let there = c.can_route && c.routes.len() > 1 && c.routes.contains(&place) && (!two || place == CallRoute::Speaker);
            set(p, there, symbol, label, c.route == Some(place));
        }
        set(&self.hold, c.can_hold, if c.is_on_hold { "play_arrow" } else { "pause" }, "Hold", c.is_on_hold);
        if !c.needs_allowing {
            // What was said about it is over.
            self.question.set_visible(false);
            self.say("");
        }
        set(&self.more, c.needs_allowing, "more_horiz", "More", self.question.get_visible());
        // Home has a "More" of its own.
        set_accessible_label(&self.more.button, "More call buttons", true);
    }
}

/// The buttons that show, as many beside each other as fit.
pub(super) fn flow<'a>(buttons: impl IntoIterator<Item = &'a PillButton>) -> gtk::FlowBox {
    let line = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(8)
        .row_spacing(8)
        .min_children_per_line(2)
        .max_children_per_line(7)
        .halign(gtk::Align::Start)
        // Its own way with Tab stops at a button that is off.
        .focusable(false)
        // No room around each cell: in line with the keypad.
        .css_classes(["px-tiles"])
        .build();
    for p in buttons {
        let place = gtk::FlowBoxChild::new();
        place.set_child(Some(&p.button));
        place.set_focusable(false);
        p.button.bind_property("visible", &place, "visible").sync_create().build();
        line.append(&place);
    }
    line
}

fn set(p: &PillButton, there: bool, symbol: &str, label: &str, on: bool) {
    p.button.set_visible(there);
    p.set(symbol, label, if on { Role::Primary } else { Role::Surface });
    toggle_class(&p.button, "cg-on", on);
    set_accessible_label(&p.button, &format!("{label}{}", if on { ", on" } else { "" }), true);
}
