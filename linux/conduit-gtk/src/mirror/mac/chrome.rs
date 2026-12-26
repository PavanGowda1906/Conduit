//! What is around the phone in the new look: the header with the status and the glass groups, and the
//! bar with the phone's buttons. `stage.rs` places both.

use super::super::model::{clock, Control, Phase, StageMode, StageModel, Tone};
use super::super::rail::{set_class, shortcut, shortcut_label};
use super::layout::{Style, HEAD_FULL};
use crate::design::mac::{ic, icon, small, Icon, ToolGroup, WindowButtons};
use crate::design::widgets::set_accessible_label;
use gtk::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

struct Button {
    control: Control,
    b: gtk::Button,
    icon: Icon,
}

pub struct Chrome {
    /// The header; dragging it moves the window.
    pub head: gtk::WindowHandle,
    /// The bar below the phone.
    pub bar: ToolGroup,
    pub more: gtk::Button,
    /// The window's own buttons, while the header is the window's right end.
    lights: gtk::Box,
    side: ToolGroup,
    dot: gtk::Box,
    status: gtk::Label,
    nav: ToolGroup,
    act: ToolGroup,
    hide: gtk::Button,
    head_buttons: Vec<Button>,
    bar_buttons: Vec<Button>,
    style: Cell<Style>,
    /// The pane covers the whole window: it has the button for the sidebar too.
    alone: Cell<bool>,
}

/// The line icon of a control in its current state.
pub fn symbol(c: Control, mode: StageMode, on: bool) -> &'static str {
    match c {
        Control::Back => ic::BACK,
        Control::Home => ic::CIRCLE,
        Control::Recents => ic::SQUARE,
        Control::VolumeDown => ic::DOWN,
        Control::VolumeUp => ic::UP,
        Control::ScreenOff => ic::MOON,
        Control::Rotate => ic::ROTATE,
        Control::Screenshot => if mode == StageMode::Camera { ic::CAMERA } else { ic::SCREENSHOT },
        Control::Record => if on { ic::STOP } else { ic::RECORD },
        Control::Keyboard => ic::KEYBOARD,
        Control::GameMode => ic::GAMEPAD,
        Control::PopOut => ic::POP_OUT,
        Control::FullScreen => ic::FULL_SCREEN,
        Control::Stop => ic::CLOSE,
        Control::Lens => ic::FLIP_CAMERA,
        Control::Torch => ic::TORCH,
        Control::Sound => if on { ic::SOUND } else { ic::MUTE },
        Control::StayAwake => ic::SUN,
        Control::External => ic::WINDOW,
    }
}

impl Chrome {
    pub fn new(press: impl Fn(Control) + 'static, hide: impl Fn() + 'static) -> Chrome {
        let press: Rc<dyn Fn(Control)> = Rc::new(press);
        let make = |g: &ToolGroup, c: Control, wide: bool| {
            let f = Rc::clone(&press);
            let b = g.button(symbol(c, StageMode::Screen, false), c.title(StageMode::Screen, false), move || f(c));
            // The keyboard stays with the phone.
            b.set_focus_on_click(false);
            set_class(&b, "phone", wide);
            let icon = b.child().and_downcast::<Icon>().unwrap_or_else(|| icon(ic::MORE, 18));
            Button { control: c, b, icon }
        };
        use Control as C;
        let (nav, act, win, bar) = (ToolGroup::new(), ToolGroup::new(), ToolGroup::new(), ToolGroup::new());
        let mut head_buttons = Vec::new();
        head_buttons.extend([C::Back, C::Home, C::Recents, C::Lens, C::Torch].map(|c| make(&nav, c, false)));
        head_buttons.extend([C::Screenshot, C::Record, C::Sound, C::Rotate].map(|c| make(&act, c, false)));
        head_buttons.push(make(&win, C::PopOut, false));
        let hide = win.button(ic::PANE, "Hide the phone", hide);
        hide.add_css_class("on");
        let bar_buttons: Vec<Button> =
            [C::Back, C::Home, C::Recents, C::Screenshot, C::Record, C::Lens, C::Torch, C::PopOut, C::FullScreen]
                .map(|c| make(&bar, c, true))
                .into();
        let more = bar.button(ic::MORE, "More", || {});
        more.add_css_class("phone");
        bar.root.add_css_class("mac-phone-bar");
        set_accessible_label(&bar.root, "Phone buttons", false);

        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.set_margin_start(14);
        line.set_margin_end(14);
        let side = ToolGroup::new();
        side.button(ic::SIDEBAR, "Show the sidebar (F9)", crate::ui::mac::toggle_sidebar);
        side.root.set_visible(false);
        line.append(&side.root);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("mac-dot");
        dot.add_css_class("bad");
        dot.set_valign(gtk::Align::Center);
        dot.set_visible(false);
        line.append(&dot);
        let status = small("");
        status.add_css_class("mac-tnum");
        status.set_ellipsize(gtk::pango::EllipsizeMode::End);
        status.set_hexpand(true);
        line.append(&status);
        for g in [&nav, &act, &win] {
            line.append(&g.root);
        }
        let lights = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        lights.append(&WindowButtons::new().root);
        lights.set_visible(false);
        line.append(&lights);
        let head = gtk::WindowHandle::new();
        head.set_child(Some(&line));
        Chrome {
            head,
            bar,
            more,
            lights,
            side,
            dot,
            status,
            nav,
            act,
            hide,
            head_buttons,
            bar_buttons,
            style: Cell::default(),
            alone: Cell::new(false),
        }
    }

    pub fn style(&self) -> Style {
        self.style.get()
    }

    pub fn set_style(&self, s: Style) {
        self.style.set(s);
    }

    /// `alone`: the pane covers the whole window. `end`: the header ends where the window does.
    pub fn set_place(&self, alone: bool, end: bool) {
        self.alone.set(alone);
        self.side.root.set_visible(alone);
        self.lights.set_visible(end);
    }

    /// The header has room for the status.
    pub fn tells(&self) -> bool {
        self.status.opacity() > 0.0
    }

    /// Fits the header into `w`: what is least needed goes first. Never call it while allocating.
    pub fn fit(&self, w: f64, m: &StageModel) {
        let toolbar = self.style.get() == Style::Toolbar && !m.is_bare();
        let ends = self.lights.is_visible().then(|| f64::from(self.lights.measure(gtk::Orientation::Horizontal, -1).1) + 10.0);
        let lights = ends.unwrap_or(0.0) + if self.alone.get() { 46.0 } else { 0.0 };
        self.act.root.set_visible(toolbar);
        let nav = toolbar && w - lights >= HEAD_FULL;
        self.nav.root.set_visible(nav);
        // The words only where they can be read.
        let groups = if nav { 345.0 } else if toolbar { 226.0 } else { 72.0 };
        self.status.set_opacity(if w - lights - 28.0 - groups >= 110.0 { 1.0 } else { 0.0 });
    }

    /// What is on no button right now, for the menu.
    pub fn overflow(&self, m: &StageModel) -> Vec<Control> {
        use Control as C;
        let all: &[Control] = match m.mode {
            StageMode::Screen => &[C::VolumeUp, C::VolumeDown, C::Keyboard, C::GameMode, C::Rotate, C::ScreenOff, C::PopOut, C::FullScreen, C::Stop],
            StageMode::Camera => &[C::Rotate, C::PopOut, C::FullScreen, C::Stop],
        };
        let shown = |c: Control| match c {
            C::Rotate => self.style.get() == Style::Toolbar && !m.is_bare(),
            C::PopOut => true,
            C::FullScreen => m.is_bare(),
            _ => false,
        };
        all.iter().copied().filter(|c| m.caps.offers(*c) && !shown(*c)).collect()
    }

    pub fn update(&self, m: &StageModel) {
        let camera = m.mode == StageMode::Camera;
        let bare = m.is_bare();
        for x in self.head_buttons.iter().chain(&self.bar_buttons) {
            let c = x.control;
            let on = m.is_on(c);
            let here = match c {
                Control::Back | Control::Home | Control::Recents | Control::Sound => !camera,
                Control::Lens | Control::Torch => camera,
                _ => true,
            };
            x.b.set_visible(here && m.caps.offers(c));
            x.icon.set_path(symbol(c, m.mode, on));
            x.b.set_sensitive(m.enabled(c));
            set_class(&x.b, "rec", c == Control::Record && on);
            set_class(&x.b, "on", on && c == Control::Torch);
            let title = c.title(m.mode, on);
            let tip = match (m.caps.why_blocked(c), shortcut(c)) {
                (Some(why), _) => format!("{title}. {why}"),
                (None, Some(s)) => format!("{title}  {}", shortcut_label(&s)),
                (None, None) => title.to_owned(),
            };
            set_accessible_label(&x.b, title, false);
            x.b.set_tooltip_text(Some(&tip));
        }
        // These two are in the header while there is one.
        for x in self.bar_buttons.iter().filter(|x| matches!(x.control, Control::PopOut | Control::FullScreen)) {
            x.b.set_visible(bare);
        }
        let hide = match (camera, m.phase.is_running()) {
            (true, true) => "Hide the phone and stop the camera",
            (false, true) => "Hide the phone and stop mirroring",
            _ => "Hide the phone",
        };
        set_accessible_label(&self.hide, hide, true);
        self.dot.set_visible(m.recording.is_some() && self.tells());
        self.status.set_text(&status_line(m));
    }
}

/// "Live, 12 ms", "Recording 01:23", "Reconnecting".
fn status_line(m: &StageModel) -> String {
    if let Some(r) = m.recording {
        return format!("Recording {}", clock(r.seconds));
    }
    let (tone, line) = m.status();
    match (&m.phase, m.stats.delay_ms) {
        (Phase::Live, Some(d)) => format!("Live, {} ms", d.round().max(1.0)),
        (Phase::Live, None) => "Live".into(),
        _ if tone == Tone::Off && m.phase == Phase::Idle => "Ready".into(),
        _ => line,
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::model::{Recording, Stats};
    use super::*;

    #[test]
    fn the_status_says_what_is_measured_and_nothing_else() {
        let mut m = StageModel { phase: Phase::Live, ..Default::default() };
        assert_eq!(status_line(&m), "Live");
        m.stats = Stats { delay_ms: Some(12.4), ..Default::default() };
        assert_eq!(status_line(&m), "Live, 12 ms");
        m.recording = Some(Recording { seconds: 83.0, bytes: 1 });
        assert_eq!(status_line(&m), "Recording 01:23");
        let m = StageModel { phase: Phase::Reconnecting, ..Default::default() };
        assert_eq!(status_line(&m), "Reconnecting");
        assert_eq!(status_line(&StageModel::default()), "No phone connected");
    }
}
