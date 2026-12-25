//! The control rail: one slim glass strip of icon buttons beside (or below) the phone. When it is
//! shorter than its buttons the least needed ones move into the menu ([`fit`]), so nothing ever
//! scrolls or gets squeezed. Also the shortcuts every control answers to.

use super::model::{Control, StageMode, StageModel};
use super::{glyph, SYM};
use crate::design::widgets::set_accessible_label;
use crate::design::GlassSurface;
use crate::shortcuts::{KeyCombo, ShortcutAction};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Button edge, gap between buttons, and the room a divider takes.
const BTN: i32 = 40;
const SPACE: i32 = 2;
const DIVIDER: i32 = 11;
const PAD: i32 = 6;
/// Thickness of the whole rail.
pub const THICKNESS: i32 = BTN + 2 * PAD;

/// Accelerators (GTK syntax). Alt is the modifier, as in scrcpy, and the same letters where scrcpy
/// has them; Conduit's Ctrl shortcuts and the desktop's Super stay free.
pub const SHORTCUTS: [(Control, &str); 16] = [
    (Control::Back, "<Alt>b"),
    (Control::Home, "<Alt>h"),
    (Control::Recents, "<Alt>s"),
    (Control::VolumeDown, "<Alt>Down"),
    (Control::VolumeUp, "<Alt>Up"),
    (Control::ScreenOff, "<Alt>o"),
    (Control::Rotate, "<Alt>r"),
    (Control::Screenshot, "<Alt>p"),
    (Control::Record, "<Alt><Shift>r"),
    (Control::Keyboard, "<Alt>k"),
    (Control::GameMode, "<Control><Alt>g"),
    (Control::PopOut, "<Alt>w"),
    (Control::FullScreen, "F11"),
    (Control::Stop, "<Alt>q"),
    (Control::Lens, "<Alt>l"),
    (Control::Torch, "<Alt>t"),
];

/// The shortcut in Settings that decides the keys of a control.
pub fn editable(c: Control) -> Option<ShortcutAction> {
    match c {
        Control::Rotate => Some(ShortcutAction::MirrorRotate),
        Control::GameMode => Some(ShortcutAction::MirrorGameMode),
        _ => None,
    }
}

/// The keys of a control now (GTK syntax): the user's own for the [`editable`] ones, else the fixed ones.
pub fn shortcut(c: Control) -> Option<String> {
    keys_of(c, editable(c).and_then(crate::shortcuts::combo))
}

fn keys_of(c: Control, own: Option<KeyCombo>) -> Option<String> {
    match (c, own) {
        (_, Some(k)) => Some(k.to_accel()),
        // Its shipped keys are the fixed ones, so none means that the user took them away.
        (Control::GameMode, None) => None,
        _ => SHORTCUTS.iter().find(|(s, _)| *s == c).map(|(_, a)| (*a).to_owned()),
    }
}

/// `"Alt+B"` for the tooltip.
pub fn shortcut_label(accel: &str) -> String {
    KeyCombo::parse(accel).map_or_else(|_| accel.to_owned(), KeyCombo::display)
}

/// The control a key press means, if any.
pub fn control_for_key(key: gdk::Key, state: gdk::ModifierType) -> Option<Control> {
    let mods = state
        & (gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK);
    SHORTCUTS.iter().find_map(|(c, _)| {
        let (k, m) = gtk::accelerator_parse(shortcut(*c)?)?;
        (k == key.to_lower() && m == mods).then_some(*c)
    })
}

/// What a place in the rail holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Button(Control),
    More,
    Divider,
}

/// The rail's content in order for a mode.
pub fn items(mode: StageMode) -> &'static [Item] {
    use Item::{Button as B, Divider as D, More};
    match mode {
        StageMode::Screen => &[
            B(Control::Back), B(Control::Home), B(Control::Recents), D,
            B(Control::VolumeUp), B(Control::VolumeDown), D,
            B(Control::Keyboard), B(Control::GameMode), B(Control::Rotate), B(Control::ScreenOff), B(Control::Screenshot), B(Control::Record), D,
            B(Control::PopOut), B(Control::FullScreen), More, D,
            B(Control::Stop),
        ],
        StageMode::Camera => &[
            B(Control::Screenshot), B(Control::Record), D,
            B(Control::Lens), B(Control::Torch), B(Control::Rotate), D,
            B(Control::PopOut), B(Control::FullScreen), More, D,
            B(Control::Stop),
        ],
    }
}

/// Order in which buttons leave a rail that is too short (larger leaves first; 0 never does).
fn rank(i: Item) -> u8 {
    match i {
        Item::Button(c) => match c {
            Control::GameMode => 10,
            Control::PopOut => 9,
            Control::ScreenOff => 8,
            Control::Rotate => 7,
            Control::Keyboard => 6,
            Control::VolumeDown | Control::VolumeUp => 5,
            Control::Record => 4,
            Control::Screenshot => 3,
            Control::FullScreen => 2,
            Control::Lens | Control::Torch => 1,
            _ => 0,
        },
        Item::More | Item::Divider => 0,
    }
}

/// Length of a rail showing `items`.
pub fn length(items: &[Item]) -> i32 {
    let mut n = 0;
    let mut len = 0;
    for i in items {
        match i {
            Item::Divider => len += DIVIDER,
            _ => {
                len += BTN;
                n += 1;
            }
        }
    }
    len + (n - 1).max(0) * SPACE
}

/// The items that fit into `room`, dropping whole ranks (volume up and down go together) and
/// dividers that no longer separate anything.
pub fn fit(all: &[Item], room: i32) -> Vec<Item> {
    let mut kept: Vec<Item> = tidy(all.to_vec());
    while length(&kept) > room {
        let worst = kept.iter().map(|i| rank(*i)).max().unwrap_or(0);
        if worst == 0 {
            break;
        }
        kept.retain(|i| rank(*i) != worst);
        kept = tidy(kept);
    }
    kept
}

fn tidy(v: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::with_capacity(v.len());
    for i in v {
        if i == Item::Divider && matches!(out.last(), None | Some(Item::Divider)) {
            continue;
        }
        out.push(i);
    }
    if out.last() == Some(&Item::Divider) {
        out.pop();
    }
    out
}

/// The symbol of a control in its current state.
pub fn symbol(c: Control, mode: StageMode, on: bool) -> &'static str {
    match c {
        Control::Back => SYM.back,
        Control::Home => SYM.home,
        Control::Recents => SYM.recents,
        Control::VolumeDown => "volume_down",
        Control::VolumeUp => "volume_up",
        Control::ScreenOff => SYM.screen_off,
        Control::Rotate => if mode == StageMode::Camera { "rotate_right" } else { "screen_rotation" },
        Control::Screenshot => if mode == StageMode::Camera { "photo_camera" } else { SYM.screenshot },
        Control::Record => if on { "stop_circle" } else { "radio_button_checked" },
        Control::Keyboard => "keyboard",
        Control::GameMode => "sports_esports",
        Control::PopOut => if on { "close_fullscreen" } else { "open_in_new" },
        Control::FullScreen => if on { "fullscreen_exit" } else { "fullscreen" },
        Control::Stop => "close",
        Control::Lens => "cameraswitch",
        Control::Torch => if on { "flashlight_on" } else { "flashlight_off" },
        Control::Sound => "volume_up",
        Control::StayAwake => "light_mode",
        Control::External => "select_window",
    }
}

mod imp {
    use super::*;

    /// Lays the buttons out along the rail and hides what does not fit.
    #[derive(Default)]
    pub struct RailStrip {
        pub slots: RefCell<Vec<(Item, gtk::Widget)>>,
        pub vertical: Cell<bool>,
        pub shown: RefCell<Vec<Item>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RailStrip {
        const NAME: &'static str = "ConduitStageRail";
        type Type = super::RailStrip;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("stage-rail");
            klass.set_accessible_role(gtk::AccessibleRole::Toolbar);
        }
    }

    impl ObjectImpl for RailStrip {
        fn dispose(&self) {
            for (_, w) in self.slots.take() {
                w.unparent();
            }
        }
    }

    impl WidgetImpl for RailStrip {
        fn measure(&self, o: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let slots = self.slots.borrow();
            for (_, w) in slots.iter() {
                let _ = w.measure(o, -1);
            }
            if (o == gtk::Orientation::Vertical) == self.vertical.get() {
                let all: Vec<Item> = slots.iter().map(|s| s.0).collect();
                (length(&fit(&all, 0)), length(&tidy(all)), -1, -1)
            } else {
                (BTN, BTN, -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let vertical = self.vertical.get();
            let slots = self.slots.borrow();
            let all: Vec<Item> = slots.iter().map(|s| s.0).collect();
            let kept = fit(&all, if vertical { height } else { width });
            // Dividers are all alike, so walk both lists together.
            let mut next = kept.iter().peekable();
            let mut at = 0;
            let mut pending_gap = false;
            for (item, w) in slots.iter() {
                let show = next.peek() == Some(&item);
                w.set_child_visible(show);
                if !show {
                    continue;
                }
                next.next();
                let (len, cross) = if *item == Item::Divider { (1, BTN / 2) } else { (BTN, BTN) };
                let lead = if *item == Item::Divider {
                    (DIVIDER - 1) / 2
                } else if pending_gap {
                    SPACE
                } else {
                    0
                };
                at += lead;
                let off = (BTN - cross) / 2;
                let r = if vertical { gdk::Rectangle::new(off, at, cross, len) } else { gdk::Rectangle::new(at, off, len, cross) };
                w.size_allocate(&r, -1);
                at += len;
                if *item == Item::Divider {
                    at += (DIVIDER - 1) / 2;
                }
                pending_gap = *item != Item::Divider;
            }
            drop(slots);
            self.shown.replace(kept);
        }
    }
}

glib::wrapper! {
    pub struct RailStrip(ObjectSubclass<imp::RailStrip>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

type OnControl = Rc<dyn Fn(Control)>;

/// A button of the rail and the look it last showed.
type Button = (Control, gtk::Button, Cell<Option<bool>>);

/// The rail widget. `root` goes into the stage; [`Rail::update`] follows the model.
pub struct Rail {
    pub root: GlassSurface,
    pub more: gtk::Button,
    strip: RailStrip,
    buttons: RefCell<Vec<Button>>,
    built: RefCell<Vec<Item>>,
    on_control: OnControl,
}

impl Rail {
    pub fn new(on_control: impl Fn(Control) + 'static) -> Rail {
        let strip: RailStrip = glib::Object::new();
        set_accessible_label(&strip, "Phone controls", false);
        let root = GlassSurface::with_child(&strip);
        root.set_radius(crate::design::tokens::shape::FULL);
        root.set_padding_all(PAD);
        root.set_elevation(1);
        // Denser than other glass: thin icons must not compete with refracted colour.
        root.set_variant(crate::design::GlassVariant::Tinted);
        let more = gtk::Button::new();
        more.add_css_class("cm-rail-btn");
        more.set_child(Some(&glyph("more_horiz", 20, false)));
        set_accessible_label(&more, "More", true);
        Rail { root, more, strip, buttons: RefCell::default(), built: RefCell::default(), on_control: Rc::new(on_control) }
    }

    pub fn set_vertical(&self, on: bool) {
        if self.strip.imp().vertical.replace(on) != on {
            self.strip.queue_resize();
        }
    }

    /// Full and smallest length, padding included.
    pub fn lengths(&self) -> (i32, i32) {
        let all = self.built.borrow();
        (length(&tidy(all.clone())) + 2 * PAD, length(&fit(&all, 0)) + 2 * PAD)
    }

    /// The length the rail really needs in `room` (whole buttons only), padding included.
    pub fn snug(&self, room: i32) -> i32 {
        length(&fit(&self.built.borrow(), room - 2 * PAD)) + 2 * PAD
    }

    /// Controls that had to leave the rail: the menu shows them.
    pub fn overflow(&self) -> Vec<Control> {
        let shown = self.strip.imp().shown.borrow();
        self.built
            .borrow()
            .iter()
            .filter(|i| !shown.contains(i))
            .filter_map(|i| if let Item::Button(c) = i { Some(*c) } else { None })
            .collect()
    }

    /// Follows the model; rebuilds only when the set of controls changes. Returns true then.
    pub fn update(&self, m: &StageModel) -> bool {
        let want: Vec<Item> = items(m.mode)
            .iter()
            .copied()
            .filter(|i| !matches!(i, Item::Button(c) if !m.caps.offers(*c)))
            .collect();
        let rebuilt = *self.built.borrow() != want;
        if rebuilt {
            self.rebuild(&want);
        }
        for (c, b, shown_on) in self.buttons.borrow().iter() {
            let on = m.is_on(*c);
            if shown_on.replace(Some(on)) != Some(on) || rebuilt {
                let filled = matches!(c, Control::Record) || on;
                b.set_child(Some(&glyph(symbol(*c, m.mode, on), 20, filled)));
                // Things that swap their icon to "undo" need no highlight as well.
                let tint = on && !matches!(c, Control::FullScreen | Control::PopOut);
                set_class(b, "on", tint);
                set_class(b, "rec", *c == Control::Record);
                set_class(b, "stop", *c == Control::Stop);
            }
            let title = c.title(m.mode, on);
            b.set_sensitive(m.enabled(*c));
            set_accessible_label(b, title, false);
            b.set_tooltip_markup(Some(&tooltip(*c, title, m.caps.why_blocked(*c))));
        }
        rebuilt
    }

    fn rebuild(&self, want: &[Item]) {
        let imp = self.strip.imp();
        for (_, w) in imp.slots.take() {
            w.unparent();
        }
        let mut buttons = Vec::new();
        let mut slots: Vec<(Item, gtk::Widget)> = Vec::new();
        for i in want {
            let w: gtk::Widget = match i {
                Item::Divider => {
                    let d = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                    d.add_css_class("cm-rail-div");
                    d.upcast()
                }
                Item::More => self.more.clone().upcast(),
                Item::Button(c) => {
                    let b = gtk::Button::new();
                    b.add_css_class("cm-rail-btn");
                    // Clicking a control must not take the keyboard away from the phone.
                    b.set_focus_on_click(false);
                    let (f, c) = (Rc::clone(&self.on_control), *c);
                    b.connect_clicked(move |_| f(c));
                    buttons.push((c, b.clone(), Cell::new(None)));
                    b.upcast()
                }
            };
            w.set_parent(&self.strip);
            slots.push((*i, w));
        }
        imp.slots.replace(slots);
        self.buttons.replace(buttons);
        self.built.replace(want.to_vec());
        self.strip.queue_resize();
    }
}

pub(super) fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

fn tooltip(c: Control, title: &str, blocked: Option<&str>) -> String {
    let esc = |s: &str| glib::markup_escape_text(s).to_string();
    match (blocked, shortcut(c)) {
        (Some(why), _) => format!("{}\n<span alpha=\"70%\">{}</span>", esc(title), esc(why)),
        (None, Some(a)) => format!("{}  <span alpha=\"65%\">{}</span>", esc(title), esc(&shortcut_label(&a))),
        (None, None) => esc(title),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_rail_moves_the_least_needed_into_the_menu() {
        for mode in [StageMode::Screen, StageMode::Camera] {
            let all = items(mode);
            let full = length(all);
            assert_eq!(fit(all, full), all);
            let mut last = usize::MAX;
            for room in (0..=full).rev() {
                let kept = fit(all, room);
                assert!(kept.len() <= last, "shrinking never brings a button back");
                last = kept.len();
                assert!(length(&kept) <= room || kept.iter().all(|i| rank(*i) == 0));
                for keep in [Item::More, Item::Button(Control::Stop)] {
                    assert!(kept.contains(&keep));
                }
                let d = kept.windows(2).any(|w| w == [Item::Divider, Item::Divider]);
                assert!(!d && kept.first() != Some(&Item::Divider) && kept.last() != Some(&Item::Divider));
                let volume = [Control::VolumeUp, Control::VolumeDown].map(|c| kept.contains(&Item::Button(c)));
                assert_eq!(volume[0], volume[1]);
            }
        }
        let least = fit(items(StageMode::Screen), 0);
        assert!(least.contains(&Item::Button(Control::Back)) && least.contains(&Item::Button(Control::Recents)));
        assert!(length(&least) + 2 * PAD < 300, "fits the smallest window");
    }

    #[test]
    fn shortcuts_are_unique_and_readable() {
        for (i, (c, a)) in SHORTCUTS.iter().enumerate() {
            assert!(SHORTCUTS.iter().skip(i + 1).all(|(c2, a2)| c2 != c && a2 != a), "{a}");
        }
        assert_eq!(shortcut_label("<Alt>b"), "Alt+B");
        assert_eq!(shortcut_label("<Alt><Shift>r"), "Alt+Shift+R");
        assert_eq!(shortcut_label("<Alt>Down"), "Alt+↓");
        assert_eq!(shortcut_label("F11"), "F11");
        assert_eq!(shortcut_label("<Control><Alt>g"), "Ctrl+Alt+G");
        for i in items(StageMode::Screen).iter().chain(items(StageMode::Camera)) {
            if let Item::Button(c) = i {
                assert!(shortcut(*c).is_some(), "{c:?} has a shortcut");
            }
        }
    }

    #[test]
    fn the_users_own_keys_replace_the_fixed_ones() {
        let own = KeyCombo::parse("<Control><Alt>t").ok();
        assert_eq!(keys_of(Control::Rotate, None).as_deref(), Some("<Alt>r"));
        assert_eq!(keys_of(Control::Rotate, own).as_deref(), Some("<Control><Alt>t"));
        assert_eq!(keys_of(Control::GameMode, own).as_deref(), Some("<Control><Alt>t"));
        assert_eq!(keys_of(Control::GameMode, None), None, "unassigned in Settings");
        assert_eq!(shortcut(Control::GameMode).as_deref(), Some("<Control><Alt>g"), "as shipped");
        let shipped = SHORTCUTS.iter().find(|s| s.0 == Control::GameMode).map(|s| s.1.to_owned());
        assert_eq!(shortcut(Control::GameMode), shipped);
    }

    #[test]
    fn tooltips_carry_the_shortcut_or_the_reason() {
        assert_eq!(tooltip(Control::Back, "Back", None), "Back  <span alpha=\"65%\">Alt+B</span>");
        assert!(tooltip(Control::Rotate, "Rotate", Some("Not on <this> route")).contains("&lt;this&gt;"));
        assert_eq!(tooltip(Control::Sound, "Sound", None), "Sound");
    }
}
