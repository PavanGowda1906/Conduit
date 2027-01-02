//! The buttons for the call's sound in Home's call card, and the rows in Settings (`CallSoundRow`, `CallDeviceMenus`
//! and the two rows of `SettingsView` on the Mac).

use super::devices::{SoundDevices, Way};
use super::rules::{self, Choice, Place};
use super::{CallSound, Status};
use crate::design::widgets::pixel::{PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::calls::{buttons::flow, call_alerts_on};
use crate::state::Changes;
use crate::ui::settings::{row_switch, small_button, wrap_label, SettingRow};
use crate::ui::Ctx;
use gtk::{gio, glib, pango, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Talking on this computer, and recording.
pub struct CallSoundRow {
    pub root: gtk::Box,
    sound: Rc<CallSound>,
    talk: PillButton,
    record: PillButton,
    menus: gtk::FlowBox,
    /// What recording means, before the first one.
    question: gtk::Box,
    explains: gtk::Label,
    status: gtk::Label,
}

impl CallSoundRow {
    pub fn new(sound: &Rc<CallSound>) -> Rc<CallSoundRow> {
        let explains = wrap_label("", &["cg-caption", "cg-ink-muted"]);
        let status = wrap_label("", &["cg-caption", "cg-ink-muted"]);
        let question = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let answers = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let yes = PillButton::new("", "Record this call", Role::Primary).button;
        let no = PillButton::new("", "Not now", Role::Surface).button;
        answers.append(&yes);
        answers.append(&no);
        question.append(&explains);
        question.append(&answers);
        question.set_visible(false);
        let r = Rc::new(CallSoundRow {
            root: gtk::Box::new(gtk::Orientation::Vertical, 10),
            sound: Rc::clone(sound),
            talk: PillButton::new("laptop_mac", "Talk on this computer", Role::Surface),
            record: PillButton::new("fiber_manual_record", "Record", Role::Surface),
            menus: device_menus(&sound.devices),
            question,
            explains,
            status,
        });
        r.root.append(&flow([&r.talk, &r.record]));
        r.root.append(&r.menus);
        r.root.append(&r.question);
        r.root.append(&r.status);
        r.on_click(&r.talk.button, |r| match r.sound.standing().place {
            Place::Phone => r.sound.talk_here(),
            _ => r.sound.talk_on_phone(None),
        });
        r.on_click(&r.record.button, |r| {
            if r.sound.standing().is_recording() {
                r.sound.stop_recording(None);
            } else if rules::is_known(&r.sound.ctx.settings.borrow().extra) {
                r.sound.record();
            } else {
                r.question.set_visible(!r.question.get_visible());
                r.draw();
            }
        });
        r.on_click(&yes, |r| {
            r.question.set_visible(false);
            r.sound.ctx.update_settings(|s| rules::set_known(&mut s.extra));
            r.sound.record();
        });
        r.on_click(&no, |r| {
            r.question.set_visible(false);
            r.draw();
        });
        let weak = Rc::downgrade(&r);
        let seen = sound.changed.add(move || {
            if let Some(r) = weak.upgrade() {
                r.draw();
            }
        });
        let sound = Rc::downgrade(sound);
        r.root.connect_destroy(move |_| {
            if let Some(s) = sound.upgrade() {
                s.changed.remove(seen);
            }
        });
        r.draw();
        r
    }

    fn on_click(self: &Rc<Self>, b: &gtk::Button, f: impl Fn(&CallSoundRow) + 'static) {
        let weak = Rc::downgrade(self);
        b.connect_clicked(move |_| {
            if let Some(r) = weak.upgrade() {
                f(&r);
            }
        });
    }

    fn draw(&self) {
        let s = self.sound.standing();
        let is_here = s.place != Place::Phone;
        if is_here {
            self.talk.set("smartphone", "Back to phone", Role::Surface);
        } else {
            self.talk.set("laptop_mac", "Talk on this computer", Role::Surface);
        }
        self.talk.button.set_visible(is_here || s.can_talk);
        self.menus.set_visible(is_here);
        let records = s.is_recording();
        if records {
            self.record.set("stop_circle", "Stop recording", Role::Primary);
        } else {
            self.record.set("fiber_manual_record", "Record", Role::Surface);
        }
        self.record.button.set_visible(records || s.can_record);
        if records || !s.can_record {
            self.question.set_visible(false);
        }
        if self.question.get_visible() {
            self.explains.set_text(&rules::question(&self.sound.folder_name()));
        }
        let status = self.sound.status();
        self.status.set_text(status.as_ref().map_or("", Status::text));
        self.status.set_visible(status.is_some());
        self.root.set_visible(s.can_talk || s.can_record || s.is_active() || status.is_some());
    }
}

// ---- Microphone and speakers -----------------------------------------------------------------------------------

/// Both menus, beside each other where there is room.
fn device_menus(devices: &Rc<SoundDevices>) -> gtk::FlowBox {
    let both = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(12)
        .row_spacing(10)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(2)
        .halign(gtk::Align::Start)
        .focusable(false)
        .css_classes(["px-tiles"])
        .build();
    for (title, way) in [("Microphone", Way::Listen), ("Speaker", Way::Play)] {
        let place = gtk::FlowBoxChild::new();
        place.set_focusable(false);
        place.set_child(Some(&device_menu(devices, title, way)));
        both.append(&place);
    }
    both
}

fn device_menu(devices: &Rc<SoundDevices>, title: &str, way: Way) -> gtk::Box {
    let menu = gtk::DropDown::from_strings(&[]);
    if crate::design::mac::enabled() {
        crate::ui::mac::style::install();
        menu.add_css_class("ms-choice");
    } else {
        menu.add_css_class("px-choice");
    }
    // Its name is what is chosen, by GTK's own doing.
    menu.update_property(&[gtk::accessible::Property::Description(title)]);
    menu.set_factory(Some(&names(&menu, false)));
    menu.set_list_factory(Some(&names(&menu, true)));
    let is_drawing = Rc::new(Cell::new(false));
    let draw = {
        let (menu, devices, is_drawing) = (menu.downgrade(), Rc::downgrade(devices), Rc::clone(&is_drawing));
        let shown = RefCell::new(Vec::new());
        move || {
            let (Some(menu), Some(devices)) = (menu.upgrade(), devices.upgrade()) else { return };
            let choice = devices.choice(way);
            let was = is_drawing.replace(true);
            let titles = choice.titles();
            if *shown.borrow() != titles {
                menu.set_model(Some(&gtk::StringList::new(&titles.iter().map(String::as_str).collect::<Vec<_>>())));
                shown.replace(titles);
            }
            menu.set_selected(u32::try_from(choice.selected()).unwrap_or(0));
            is_drawing.set(was);
            menu.set_tooltip_text(Some(choice.name()));
        }
    };
    draw();
    let draw = Rc::new(draw);
    let seen = {
        let draw = Rc::clone(&draw);
        devices.changed.add(move || draw())
    };
    let weak = Rc::downgrade(devices);
    menu.connect_selected_notify(move |m| {
        let Some(devices) = weak.upgrade().filter(|_| !is_drawing.get()) else { return };
        match devices.choice(way).picked(m.selected() as usize) {
            Some(device) => devices.choose(way, device),
            None => draw(),
        }
    });
    let weak = Rc::downgrade(devices);
    menu.connect_destroy(move |_| {
        if let Some(d) = weak.upgrade() {
            d.changed.remove(seen);
        }
    });
    let whole = gtk::Box::new(gtk::Orientation::Vertical, 4);
    whole.append(&text(title, &["cg-caption", "cg-ink-muted"]));
    whole.append(&menu);
    whole
}

/// Sound devices have long names: cut in the button, whole in the list, where the chosen one has a tick.
fn names(menu: &gtk::DropDown, is_list: bool) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let ticks: Rc<RefCell<Vec<(glib::WeakRef<gtk::ListItem>, glib::WeakRef<gtk::Image>)>>> = Rc::default();
    let tick = |item: &gtk::ListItem, image: &gtk::Image, selected: u32| image.set_opacity(if item.position() == selected { 1.0 } else { 0.0 });
    if is_list {
        let ticks = Rc::clone(&ticks);
        menu.connect_selected_notify(move |m| {
            ticks.borrow_mut().retain(|(item, image)| {
                let (Some(item), Some(image)) = (item.upgrade(), image.upgrade()) else { return false };
                tick(&item, &image, m.selected());
                true
            });
        });
    }
    f.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let label = gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::End).build();
        if !is_list {
            label.set_width_chars(18);
            label.set_max_width_chars(26);
            return item.set_child(Some(&label));
        }
        label.set_max_width_chars(60);
        label.set_hexpand(true);
        let image = gtk::Image::from_icon_name("object-select-symbolic");
        image.set_accessible_role(gtk::AccessibleRole::Presentation);
        ticks.borrow_mut().push((item.downgrade(), image.downgrade()));
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.append(&label);
        line.append(&image);
        item.set_child(Some(&line));
    });
    let menu = menu.downgrade();
    f.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let Some(child) = item.child() else { return };
        let label = child.clone().downcast::<gtk::Label>().ok().or_else(|| child.first_child().and_downcast());
        if let (Some(l), Some(s)) = (label, item.item().and_downcast::<gtk::StringObject>()) {
            let title = s.string();
            if is_list {
                // The list is as narrow as its words allow.
                l.set_width_chars(i32::try_from(title.chars().count().min(48)).unwrap_or(48));
            }
            l.set_text(if is_list { &title } else { Choice::short(&title) });
        }
        if let (Some(image), Some(m)) = (child.last_child().and_downcast::<gtk::Image>(), menu.upgrade()) {
            tick(item, &image, m.selected());
        }
    });
    f
}

// ---- Settings ----------------------------------------------------------------------------------------------------

const TITLE: &str = "Record calls, talk through this computer";

/// One switch for both buttons in a call, and the way to the recordings.
pub fn settings_row(ctx: &Ctx, sound: &Rc<CallSound>) -> gtk::ListBoxRow {
    let r = SettingRow::new(Some("mic"), TITLE, "");
    r.row.set_widget_name("call_sound");
    let sw = row_switch(sound.is_wanted(), TITLE);
    sw.set_sensitive(CallSound::is_built());
    let folder = small_button("Recordings", false);
    set_accessible_label(&folder, "Open the folder with the recordings", false);
    let (c, s) = (ctx.clone(), Rc::clone(sound));
    folder.connect_clicked(move |_| open_folder(&c, &s));
    r.set_trailing(&folder);
    r.append_trailing(&sw);
    r.row.set_activatable(CallSound::is_built());
    set_accessible_label(&r.row, TITLE, false);
    let (c, s) = (ctx.clone(), Rc::clone(sound));
    sw.connect_active_notify(move |sw| {
        let on = sw.is_active();
        if on != rules::is_wanted(&c.settings.borrow().extra) {
            c.update_settings(|st| rules::set_wanted(&mut st.extra, on));
            s.switched();
        }
    });
    let (c, line, switch) = (ctx.clone(), r.clone(), sw.downgrade());
    follow(ctx, sound, &r.row, move |s| {
        let extra = c.settings.borrow().extra.clone();
        if let Some(sw) = switch.upgrade() {
            sw.set_active(CallSound::is_built() && rules::is_wanted(&extra));
        }
        line.set_subtitle(&if !CallSound::is_built() {
            rules::NOT_BUILT.to_owned()
        } else if !call_alerts_on(&extra) {
            rules::NO_ALERTS.to_owned()
        } else if !rules::is_wanted(&extra) {
            rules::OFF.to_owned()
        } else {
            s.ability().map_or_else(|| rules::UNKNOWN.to_owned(), rules::ability_line)
        });
    });
    let s = Rc::clone(sound);
    r.row.connect_map(move |_| s.check(true));
    r.row
}

/// Which microphone and which speakers, before there is a call.
pub fn devices_row(ctx: &Ctx, sound: &Rc<CallSound>) -> gtk::ListBoxRow {
    let r = SettingRow::new(Some("headphones"), "Sound of calls on this computer", "What you talk and listen with. You can also change it during the call");
    r.row.set_widget_name("call_devices");
    r.row.set_activatable(false);
    r.row.set_focusable(false);
    let menus = device_menus(&sound.devices);
    menus.set_margin_top(10);
    r.add_under(&menus);
    let (c, row) = (ctx.clone(), r.row.downgrade());
    follow(ctx, sound, &r.row, move |s| {
        if let Some(row) = row.upgrade() {
            row.set_visible(s.is_wanted() && call_alerts_on(&c.settings.borrow().extra));
        }
    });
    let s = Rc::clone(sound);
    r.row.connect_map(move |_| s.devices.start());
    r.row
}

/// Runs `draw` now and after every change it may depend on, for as long as `row` is there.
fn follow(ctx: &Ctx, sound: &Rc<CallSound>, row: &gtk::ListBoxRow, draw: impl Fn(&CallSound) + 'static) {
    draw(sound);
    let draw = Rc::new(draw);
    let (weak, again) = (Rc::downgrade(sound), Rc::clone(&draw));
    let seen = sound.changed.add(move || {
        if let Some(s) = weak.upgrade() {
            again(&s);
        }
    });
    let weak = Rc::downgrade(sound);
    let id = ctx.state.listen(move |_, ch| {
        if let Some(s) = weak.upgrade().filter(|_| ch.contains(Changes::SETTINGS)) {
            draw(&s);
        }
    });
    let (state, weak, id) = (Rc::clone(&ctx.state), Rc::downgrade(sound), Cell::new(Some(id)));
    row.connect_destroy(move |_| {
        if let Some(s) = weak.upgrade() {
            s.changed.remove(seen);
        }
        if let Some(id) = id.take() {
            state.unlisten(id);
        }
    });
}

fn open_folder(ctx: &Ctx, sound: &CallSound) {
    let folder = sound.folder();
    if !folder.is_dir() {
        return ctx.toast("The folder is created with the first recording");
    }
    let c = ctx.clone();
    gtk::FileLauncher::new(Some(&gio::File::for_path(folder))).launch(ctx.window().as_ref(), None::<&gio::Cancellable>, move |r| {
        if r.is_err() {
            c.toast("The folder could not be opened.");
        }
    });
}
