//! Where the phone's sound plays, as in Apple's Control Center: click the icon and pick the phone or this
//! computer. What follows from the choice is in [`crate::features::phone_sound`].

use crate::design::icon::{self, sym};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::phone_sound::{Output, PhoneSoundService, View};
use crate::ui::Ctx;
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const HERE: &str = "This computer";
const WIDTH: i32 = 248;

/// Which rows can be picked, and what is said below them.
fn offer(v: View) -> (bool, bool, Option<&'static str>) {
    let note = if v.carried {
        Some("An open phone window plays the sound here until you close it.")
    } else if v.output == Output::Phone && !v.available {
        Some("Plug in the cable once to hear the phone here. After that it also works over Wi-Fi.")
    } else {
        None
    };
    (!v.carried, v.output == Output::Computer || v.available, note)
}

pub(super) struct SoundOutputButton {
    me: Weak<SoundOutputButton>,
    ctx: Ctx,
    sound: Rc<PhoneSoundService>,
    pub button: gtk::MenuButton,
    pop: gtk::Popover,
    /// What this computer plays through, once asked.
    device: RefCell<Option<String>>,
    /// Sample content only.
    pub sample: Cell<Option<View>>,
}

impl SoundOutputButton {
    pub fn new(ctx: &Ctx, sound: &Rc<PhoneSoundService>) -> Rc<SoundOutputButton> {
        let button = gtk::MenuButton::new();
        button.set_child(Some(&icon::icon("airplay", 16, true)));
        button.set_size_request(28, 28);
        button.set_valign(gtk::Align::Center);
        for c in ["np-btn", "np-out"] {
            button.add_css_class(c);
        }
        let pop = crate::ui::phones::plain_popover();
        button.set_popover(Some(&pop));
        let b = Rc::new_cyclic(|me: &Weak<SoundOutputButton>| SoundOutputButton {
            me: me.clone(),
            ctx: ctx.clone(),
            sound: Rc::clone(sound),
            button,
            pop,
            device: RefCell::default(),
            sample: Cell::default(),
        });
        let weak = Rc::downgrade(&b);
        b.pop.connect_show(move |_| {
            if let Some(b) = weak.upgrade() {
                b.fill();
                b.ask_device();
            }
        });
        b.render();
        b
    }

    fn view(&self) -> View {
        self.sample.get().unwrap_or_else(|| self.sound.view())
    }

    pub fn render(&self) {
        super::toggle_class(&self.button, "np-on", self.is_here());
        set_accessible_label(&self.button, "Sound output", true);
        self.describe();
        if self.pop.is_visible() {
            self.fill();
        }
    }

    /// Where the sound plays, for a screen reader. The phone's name may come later than the button.
    pub fn describe(&self) {
        let value = if self.is_here() { HERE.to_owned() } else { self.phone() };
        self.button.update_property(&[gtk::accessible::Property::Description(&value)]);
    }

    pub fn is_here(&self) -> bool {
        self.view().output == Output::Computer
    }

    fn phone(&self) -> String {
        if crate::design::demo::enabled() {
            return crate::design::demo::DEVICE_NAME.to_owned();
        }
        self.ctx.state.with(|d| d.phone_name())
    }

    fn ask_device(&self) {
        if crate::design::demo::enabled() {
            return;
        }
        let me = self.me.clone();
        self.ctx.hub.spawn(conduit_platform::sound_output::default_output_name(), move |name| {
            let Some(b) = me.upgrade() else { return };
            if *b.device.borrow() != name {
                b.device.replace(name);
                b.fill();
            }
        });
    }

    fn fill(&self) {
        self.pop.set_child(Some(&self.picker()));
    }

    pub fn picker(&self) -> gtk::Box {
        let view = self.view();
        let (phone_on, here_on, note) = offer(view);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
        list.set_size_request(WIDTH, -1);
        let head = text("Play the phone's sound on", &["np-out-head"]);
        list.append(&head);
        let device = self.device.borrow().clone();
        let detail = device.as_deref().unwrap_or(if self.sample.get().is_some() { "Sample speakers" } else { " " });
        for (symbol, name, detail, output, enabled) in [
            (sym::PHONE, self.phone().as_str(), "The phone itself", Output::Phone, phone_on),
            ("laptop_mac", HERE, detail, Output::Computer, here_on),
        ] {
            let row = row(symbol, name, detail, view.output == output);
            row.set_sensitive(enabled);
            let me = self.me.clone();
            row.connect_clicked(move |_| {
                if let Some(b) = me.upgrade() {
                    b.pop.popdown();
                    if b.view().output != output {
                        // After the menu is gone: the choice draws it anew.
                        let sound = Rc::clone(&b.sound);
                        glib::idle_add_local_once(move || sound.choose(output));
                    }
                }
            });
            list.append(&row);
        }
        if let Some(note) = note {
            let l = text(note, &["np-out-note"]);
            l.set_wrap(true);
            l.set_max_width_chars(30);
            list.append(&l);
        }
        list
    }
}

fn row(symbol: &str, name: &str, detail: &str, on: bool) -> gtk::Button {
    let dot = gtk::CenterBox::new();
    dot.add_css_class("np-out-dot");
    dot.set_valign(gtk::Align::Center);
    dot.set_center_widget(Some(&icon::icon(symbol, 18, on)));
    let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
    words.set_valign(gtk::Align::Center);
    words.set_hexpand(true);
    for (t, class) in [(name, "np-out-name"), (detail, "np-out-detail")] {
        let l = text(t, &[class]);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.set_max_width_chars(1);
        l.set_hexpand(true);
        words.append(&l);
    }
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.append(&dot);
    line.append(&words);
    if on {
        let check = icon::icon(sym::CHECK, 18, false);
        check.add_css_class("np-out-check");
        line.append(&check);
    }
    let b = gtk::Button::new();
    b.add_css_class("np-out-row");
    super::toggle_class(&b, "np-chosen", on);
    b.set_child(Some(&line));
    let chosen = if on { ", chosen" } else { "" };
    set_accessible_label(&b, &format!("{name}, {}{chosen}", detail.trim()), false);
    b
}

pub(super) const CSS: &str = r"
menubutton.np-out > button { min-width: 28px; min-height: 28px; }
menubutton.np-out.np-on > button, menubutton.np-out.np-on > button:hover { background-color: @cg_ink; color: @cg_float; }
.np-art menubutton.np-out.np-on > button, .np-art menubutton.np-out.np-on > button:hover { background-color: white; color: black; }
.np-out-head { font-size: 12px; font-weight: 600; color: @cg_ink_muted; padding: 4px 10px; }
.np-out-note { font-size: 11.5px; color: @cg_ink_muted; padding: 6px 10px; }
button.np-out-row {
  padding: 7px 10px; border-radius: 14px; border: none; box-shadow: none; background: none; color: @cg_ink;
  transition: background-color 150ms ease-out;
}
button.np-out-row:hover { background-color: alpha(@cg_ink, 0.07); }
button.np-out-row:disabled { opacity: 0.45; }
button.np-out-row:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
.np-out-dot { min-width: 34px; min-height: 34px; border-radius: 999px; background-color: alpha(@cg_ink, 0.08); }
.np-chosen .np-out-dot { background-color: alpha(@cg_lens_accent, 0.22); color: @cg_lens_accent; }
.np-out-name { font-size: 14px; font-weight: 600; }
.np-out-detail { font-size: 11.5px; color: @cg_ink_muted; }
.np-out-check { color: @cg_lens_accent; }
.np-out-sample { padding: 8px; border-radius: 20px; background-color: @cg_float; color: @cg_ink; box-shadow: 0 6px 24px alpha(black, 0.3); }
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_with_the_sound_keeps_it_and_a_missing_way_is_explained() {
        let v = |output, carried, available| View { output, carried, available };
        assert_eq!(offer(v(Output::Phone, false, true)), (true, true, None));
        assert_eq!(offer(v(Output::Computer, false, true)), (true, true, None));
        let (phone, here, note) = offer(v(Output::Computer, true, true));
        assert!(!phone && here && note.is_some_and(|n| n.starts_with("An open phone window")));
        let (phone, here, note) = offer(v(Output::Phone, false, false));
        assert!(phone && !here && note.is_some_and(|n| n.starts_with("Plug in the cable once")));
        // Chosen while the phone is away for a moment: it can be taken back, and nothing is wrong.
        assert_eq!(offer(v(Output::Computer, false, false)), (true, true, None));
    }
}
