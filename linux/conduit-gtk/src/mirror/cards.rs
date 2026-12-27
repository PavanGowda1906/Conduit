//! The two cards of the Mirror & Camera page that start something of this module: the phone's screen
//! and its camera, each with its settings.

use super::controller::{Controller, Env};
use super::env::{AppEnv, ZOOM};
use super::last_take::LastTakeStrip;
use super::model::*;
use super::parts::{caption, card, hint, row_line, section, well, ChipList, Head, SwitchRow};
use super::popovers::{Choices, Panel, Slider, WebcamPanel};
use super::quality::{rate_range, rate_words, CODECS, RATE, RATE_NAME};
use crate::design::icon::sym;
use crate::design::widgets::pixel::{self, PillButton, Role, Tile};
use crate::design::widgets::set_accessible_label;
use crate::design::GlassSurface;
use super::window_rows::WindowRows;
use crate::scrcpy_ui::camera_aspect::ASPECTS;
use crate::scrcpy_ui::mirror_prefs::{AUTO_FPS, MAX_SIZES};
use crate::scrcpy_ui::prefs::{CameraQuality, MirrorSwitch};
use crate::scrcpy_ui::Scrcpy;
use adw::prelude::*;
use conduit_scrcpy::config::Preset;
use std::cell::RefCell;
use std::rc::Rc;

/// What the cards read and change.
#[derive(Clone)]
pub(super) struct Links {
    pub env: Rc<AppEnv>,
    pub scrcpy: Rc<Scrcpy>,
    pub controller: Rc<Controller>,
    pub actions: StageActions,
}

// ---- Words --------------------------------------------------------------------------------------------

fn is_on(phase: &Phase) -> bool {
    phase.is_running() || matches!(phase, Phase::Elsewhere(_))
}

/// The big button of a card: symbol, words and colour.
fn go_words(mode: StageMode, phase: &Phase, wireless: bool, recording: bool) -> (&'static str, &'static str, Role) {
    match (mode, is_on(phase)) {
        (StageMode::Screen, true) => (sym::CLOSE, "Stop Mirror", Role::Danger),
        (StageMode::Screen, false) if wireless => (sym::PLAY, "Start Wireless Mirror", Role::Primary),
        (StageMode::Screen, false) => (sym::PLAY, "Start Mirror", Role::Primary),
        (StageMode::Camera, true) if recording => (sym::CLOSE, "Stop Recording & Camera", Role::Danger),
        (StageMode::Camera, true) => (sym::CLOSE, "Stop Camera Preview", Role::Danger),
        (StageMode::Camera, false) => (sym::PLAY, "Start Camera Preview", Role::Primary),
    }
}

/// The line under a card's name. `m` describes the mode on show, which may be the other one.
fn line_of(mode: StageMode, phase: &Phase, m: &StageModel) -> String {
    let mine = m.mode == mode;
    let note = || m.note.clone().filter(|_| mine);
    let route = m.route.as_ref().filter(|r| mine || r.kind == RouteKind::Usb);
    match phase {
        Phase::NoPhone => "No phone connected".into(),
        Phase::Elsewhere(s) | Phase::Ended(s) => s.clone(),
        Phase::Starting => note().unwrap_or_else(|| "Starting".into()),
        Phase::Reconnecting => note().unwrap_or_else(|| "Reconnecting".into()),
        Phase::Live if m.toggles.popped_out => "In its own window".into(),
        Phase::Live => "Beside the pages".into(),
        Phase::Idle => match (mode, route.map(|r| (r.kind, r.link))) {
            (StageMode::Camera, _) => "Use it here or as a webcam".into(),
            (_, Some((RouteKind::Usb, _))) => "scrcpy over USB".into(),
            (_, Some((RouteKind::Wifi, link))) => format!("scrcpy over encrypted {link}"),
            (_, Some((RouteKind::Companion, link))) => format!("Basic view over encrypted {link}"),
            (_, None) => "See and use your phone here".into(),
        },
    }
}

fn badge_of(mode: StageMode, phase: &Phase, recording: bool) -> Option<&'static str> {
    let shown = matches!(phase, Phase::Live | Phase::Elsewhere(_));
    match mode {
        _ if !shown => None,
        StageMode::Screen => Some("Live"),
        StageMode::Camera if recording => Some("Recording"),
        StageMode::Camera => Some("Streaming"),
    }
}

/// What the preset asks for, or the user's own numbers.
fn preset_line(q: &Quality) -> String {
    match q.preset {
        Some(p) => preset_detail(p),
        None if q.auto_fps => format!("Custom · {AUTO_FPS} · {} Mbit/s", q.mbps),
        None => format!("Custom · {} fps · {} Mbit/s", q.fps, q.mbps),
    }
}

fn record_words(r: Option<Recording>) -> String {
    match r {
        None => "Record".into(),
        Some(r) => format!("Stop Recording · {} · {}", clock(r.seconds), gtk::glib::format_size(r.bytes)),
    }
}

/// The phone's camera can be turned by hand; the first choice follows how the phone is held.
const TURNS: [(Option<u16>, &str); 5] =
    [(None, "Auto"), (Some(0), "0°"), (Some(90), "90°"), (Some(180), "180°"), (Some(270), "270°")];

fn zoom_words(z: f64) -> String {
    format!("{z:.1}×")
}

// ---- Options ------------------------------------------------------------------------------------------

/// These are with the camera's recordings, for the screen's recordings too.
fn about_recording(id: OptId) -> bool {
    matches!(id, OptId::Microphone | OptId::RecordMkv | OptId::RecordFolder | OptId::OpenFolder)
}

fn symbol_of(id: OptId) -> &'static str {
    match id {
        OptId::StartOnOpen => sym::PLAY,
        OptId::ScreenOffAtStart => "mobile_off",
        OptId::TrueMouse => "mouse",
        OptId::PreferExternal => "open_in_new",
        OptId::Microphone => "mic",
        OptId::CameraWindow => "select_window",
        OptId::RecordMkv => "movie",
        OptId::RecordFolder => sym::FILES,
        OptId::OpenFolder => "folder_open",
    }
}

enum OptRow {
    Switch(SwitchRow),
    Button(gtk::Label),
}

/// Options as rows of a group.
struct OptRows {
    group: gtk::Box,
    links: Links,
    mode: StageMode,
    rows: RefCell<Vec<(OptId, OptRow)>>,
}

impl OptRows {
    fn new(group: &gtk::Box, links: &Links, mode: StageMode) -> OptRows {
        OptRows { group: group.clone(), links: links.clone(), mode, rows: RefCell::default() }
    }

    fn row(&self, o: &Opt) -> OptRow {
        let (l, id, mode) = (self.links.clone(), o.id, self.mode);
        let pick = move || {
            l.env.option(id, mode);
            l.controller.follow();
        };
        if o.on.is_some() {
            let r = SwitchRow::new(symbol_of(id), o.title, &o.detail, move |_| pick());
            self.group.append(&r.root);
            return OptRow::Switch(r);
        }
        let (line, detail) = row_line(symbol_of(id), o.title, &o.detail);
        let end = super::glyph("chevron_right", 18, false);
        end.set_valign(gtk::Align::Center);
        line.append(&end);
        let b = gtk::Button::new();
        b.add_css_class("px-row");
        b.set_child(Some(&line));
        set_accessible_label(&b, o.title, false);
        b.connect_clicked(move |_| pick());
        self.group.append(&b);
        OptRow::Button(detail)
    }

    fn set(&self, options: &[Opt]) {
        // Which options there are does not change while the app runs.
        if self.rows.borrow().is_empty() {
            let rows = options.iter().map(|o| (o.id, self.row(o))).collect();
            self.rows.replace(rows);
            pixel::mark_ends(&self.group);
        }
        for (id, row) in self.rows.borrow().iter() {
            let Some(o) = options.iter().find(|o| o.id == *id) else { continue };
            match row {
                OptRow::Switch(r) => {
                    r.set(o.on == Some(true));
                    r.set_detail(&o.detail);
                }
                OptRow::Button(l) => l.set_text(&o.detail),
            }
        }
    }
}

/// The button at the end of a card: it starts what the card is about, or stops it.
fn go_button(mode: StageMode, links: &Links) -> PillButton {
    let b = PillButton::new(sym::PLAY, "", Role::Primary);
    b.button.add_css_class("mp-go");
    let c = Rc::clone(&links.controller);
    b.button.connect_clicked(move |_| {
        if is_on(&c.phase_of(mode)) {
            c.stop_of(mode);
        } else {
            c.start(mode);
        }
    });
    b
}

// ---- The screen ---------------------------------------------------------------------------------------

/// The first of the presets are the Mac's, in a strip as there; what Linux has beyond them follows as chips.
const MAC_PRESETS: usize = 3;

pub(super) struct ScreenCard {
    pub root: GlassSurface,
    links: Links,
    head: Head,
    preset: Choices,
    more_presets: Choices,
    preset_line: gtk::Label,
    rate: Slider,
    size: ChipList,
    fps: ChipList,
    codec: ChipList,
    codec_box: gtk::Box,
    note: gtk::Label,
    sound: SwitchRow,
    awake: SwitchRow,
    window: WindowRows,
    options: OptRows,
    go: PillButton,
}

impl ScreenCard {
    pub fn new(links: &Links, q: &Quality) -> ScreenCard {
        let (root, col) = card();
        let head = Head::new(sym::SCREEN, "Screen Mirror");
        let weak = Rc::downgrade(&links.controller);
        head.append(&crate::embed::meter::on_card(links.env.ctx(), move || weak.upgrade()?.screen_reading()));
        let edit = Rc::clone(&links.actions.quality);

        let titles = Preset::USER_CHOICES.map(|p| p.title().to_owned());
        let pick = |from: usize| {
            let f = Rc::clone(&edit);
            move |i: usize| {
                if let Some(p) = Preset::USER_CHOICES.get(from + i) {
                    f(QualityEdit::Preset(*p));
                }
            }
        };
        let preset = Choices::new(&titles[..MAC_PRESETS], "Streaming preset", pick(0));
        let more_presets = Choices::chips(&titles[MAC_PRESETS..], "More streaming presets", pick(MAC_PRESETS));
        // Words of different lengths: each gets what it needs, and a share of the rest.
        if let Some(row) = preset.root.downcast_ref::<gtk::Box>() {
            row.set_homogeneous(false);
            let mut b = row.first_child();
            while let Some(w) = b {
                w.set_hexpand(true);
                b = w.next_sibling();
            }
        }
        let presets = section("Streaming preset", &preset.root);
        presets.append(&more_presets.root);
        let preset_line = hint("");
        presets.append(&preset_line);

        let f = Rc::clone(&edit);
        let rate = Slider::new(RATE, RATE_NAME, rate_range(q), rate_words, move |v| f(QualityEdit::Mbps(v as u32)));
        let rate_box = well(&rate.root);
        let ends = gtk::CenterBox::new();
        let (lo, hi) = q.mbps_range;
        let mark = |v: u32| hint_end(&rate_words(f64::from(v)));
        ends.set_start_widget(Some(&mark(lo)));
        ends.set_center_widget(Some(&mark((lo + hi) / 2)));
        ends.set_end_widget(Some(&mark(hi)));
        rate_box.append(&ends);

        let f = Rc::clone(&edit);
        let size = ChipList::new("Max size", move |i| {
            if let Some((px, _)) = MAX_SIZES.get(i) {
                f(QualityEdit::MaxSize(*px));
            }
        });
        let (f, values) = (Rc::clone(&edit), q.fps_choices.clone());
        // Auto comes first.
        let fps = ChipList::new("Frame rate", move |i| match i.checked_sub(1) {
            None => f(QualityEdit::AutoFps),
            Some(i) => {
                if let Some(v) = values.get(i) {
                    f(QualityEdit::Fps(*v));
                }
            }
        });
        let f = Rc::clone(&edit);
        let codec = ChipList::new("Codec", move |i| {
            if let Some(c) = CODECS.get(i) {
                f(QualityEdit::Codec(c.0));
            }
        });
        let codec_box = section("Codec", &codec.root);
        let note = hint("");

        let rows = pixel::group();
        let press = |c: Control, l: &Links| {
            let l = l.clone();
            move |_| l.controller.press(c)
        };
        let sound = SwitchRow::new(
            sym::VOLUME_UP,
            "Phone sound here",
            "Plays on this computer while mirroring",
            press(Control::Sound, links),
        );
        let awake = SwitchRow::new("light_mode", "Stay awake", "The phone's screen doesn't time out", press(Control::StayAwake, links));
        rows.append(&sound.root);
        rows.append(&awake.root);
        let window = WindowRows::new(links);
        window.append_to(&rows);
        let options = OptRows::new(&rows, links, StageMode::Screen);
        let go = go_button(StageMode::Screen, links);
        for w in [
            head.root.upcast_ref::<gtk::Widget>(),
            presets.upcast_ref(),
            rate_box.upcast_ref(),
            section("Max size", &size.root).upcast_ref(),
            section("Max FPS", &fps.root).upcast_ref(),
            codec_box.upcast_ref(),
            window.rotation_box.upcast_ref(),
            note.upcast_ref(),
            rows.upcast_ref(),
            go.button.upcast_ref(),
        ] {
            col.append(w);
        }
        let links = links.clone();
        ScreenCard {
            root, links, head, preset, more_presets, preset_line, rate, size, fps, codec, codec_box, note, sound, awake,
            window, options, go,
        }
    }

    /// The check marks of the presets: the words and a mark don't fit a very narrow window.
    pub fn preset_checks(&self) -> &[gtk::Widget] {
        &self.preset.checks
    }

    pub fn update(&self, m: &StageModel, phase: &Phase) {
        let (mode, q, env) = (StageMode::Screen, &m.quality, &self.links.env);
        self.head.set(&line_of(mode, phase, m), badge_of(mode, phase, false), matches!(phase, Phase::Ended(_)));
        let at = q.preset.and_then(|p| Preset::USER_CHOICES.iter().position(|c| *c == p));
        self.preset.set(at.filter(|i| *i < MAC_PRESETS));
        self.more_presets.set(at.and_then(|i| i.checked_sub(MAC_PRESETS)));
        self.preset_line.set_text(&preset_line(q));
        self.rate.set(f64::from(q.mbps));
        self.size.set(&MAX_SIZES.map(|s| s.1), MAX_SIZES.iter().position(|s| s.0 == q.max_size));
        let mut fps = vec![AUTO_FPS.to_owned()];
        fps.extend(q.fps_choices.iter().map(|f| format!("{f} fps")));
        let at = q.fps_choices.iter().position(|v| *v == q.fps).map(|i| i + 1);
        self.fps.set(&fps, if q.auto_fps { Some(0) } else { at });
        self.codec.set(&CODECS.map(|c| c.1), CODECS.iter().position(|c| c.0 == q.codec));
        self.codec_box.set_visible(q.codec_choice);
        let note = q.note.as_deref().filter(|_| m.mode == mode);
        self.note.set_text(note.unwrap_or(""));
        self.note.set_visible(note.is_some());
        self.sound.set(env.switch(MirrorSwitch::Sound));
        self.awake.set(m.toggles.stay_awake);
        self.window.update(env, m.is_basic());
        self.options.set(&kept(env.options_of(mode), false));
        let wireless = m.route.as_ref().is_some_and(|r| r.kind != RouteKind::Usb);
        let (symbol, words, role) = go_words(mode, phase, wireless, false);
        self.go.set(symbol, words, role);
        self.go.button.set_sensitive(*phase != Phase::NoPhone);
    }
}

/// The options that are about recordings, or the others. The phone's dark screen has a switch of its own here.
fn kept(options: Vec<Opt>, recording: bool) -> Vec<Opt> {
    options.into_iter().filter(|o| about_recording(o.id) == recording && o.id != OptId::ScreenOffAtStart).collect()
}

/// A short word under the end of a slider.
fn hint_end(s: &str) -> gtk::Label {
    crate::design::widgets::text(s, &["cg-caption", "cg-ink-muted", "cm-tnum"])
}

// ---- The camera ---------------------------------------------------------------------------------------

pub(super) struct CameraCard {
    pub root: GlassSurface,
    links: Links,
    head: Head,
    /// Lens, orientation, zoom and light: they wait while a recording runs.
    held: [gtk::Widget; 3],
    lens: Choices,
    turn: ChipList,
    physical: gtk::Label,
    aspect: ChipList,
    aspect_note: gtk::Label,
    quality: ChipList,
    quality_line: gtk::Label,
    zoom: Slider,
    reset: gtk::Button,
    light: Tile,
    webcam: WebcamPanel,
    options: OptRows,
    take: gtk::Label,
    record: PillButton,
    recording: OptRows,
    held_note: gtk::Label,
    last: LastTakeStrip,
    go: PillButton,
}

impl CameraCard {
    pub fn new(links: &Links, m: &StageModel) -> CameraCard {
        let (root, col) = card();
        let head = Head::new(sym::CAMERA, "Phone Camera");
        let env = Rc::clone(&links.env);
        let lens = Choices::new(&["Back Camera".to_owned(), "Front Camera".to_owned()], "Camera lens", move |i| {
            env.set_front_camera(i == 1);
        });
        let lens_box = section("Camera lens", &lens.root);

        let env = Rc::clone(&links.env);
        let turn = ChipList::new("Orientation", move |i| {
            if let Some((to, _)) = TURNS.get(i) {
                env.edit_camera(|v| v.orientation = *to);
            }
        });
        let turn_head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        turn_head.append(&caption("Orientation"));
        let physical = crate::design::widgets::text("", &["cg-caption", "cg-accent-ink", "cm-tnum"]);
        turn_head.append(&physical);
        let turn_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
        turn_box.append(&turn_head);
        turn_box.append(&turn.root);
        turn_box.append(&hint("Auto follows how the phone is held; pick an angle to lock it."));

        let env = Rc::clone(&links.env);
        let aspect = ChipList::new("Aspect ratio", move |i| {
            if let Some((a, _)) = ASPECTS.get(i) {
                env.set_aspect(*a);
            }
        });
        let aspect_box = section("Aspect ratio", &aspect.root);
        let aspect_note = hint("");
        aspect_box.append(&aspect_note);

        let f = Rc::clone(&links.actions.quality);
        let quality = ChipList::new("Camera quality", move |i| {
            if let Some(q) = CameraQuality::ALL.get(i) {
                f(QualityEdit::Camera(*q));
            }
        });
        let quality_box = section("Quality", &quality.root);
        let quality_line = hint("");
        quality_box.append(&quality_line);

        let env = Rc::clone(&links.env);
        let zoom = Slider::new("Zoom", "Camera zoom", (1.0, ZOOM, 0.1), zoom_words, move |z| env.edit_camera(|v| v.zoom = z));
        let reset = pixel::link("Reset", false);
        let env = Rc::clone(&links.env);
        reset.connect_clicked(move |_| env.edit_camera(|v| v.zoom = 1.0));
        zoom.head.append(&reset);
        let zoom_box = well(&zoom.root);

        let light = Tile::new(sym::FLASHLIGHT, "Torch (Flashlight)");
        let env = Rc::clone(&links.env);
        light.button.connect_clicked(move |_| env.toggle_torch());

        let webcam = WebcamPanel::new(m, &links.actions);
        let panel = webcam.root();
        // As wide as the card, not as a popover.
        panel.set_size_request(-1, -1);
        let rows = pixel::group();
        let options = OptRows::new(&rows, links, StageMode::Camera);

        let title = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        title.append(&caption("Recording"));
        let take = hint_end("");
        title.append(&take);
        let record = PillButton::new("radio_button_checked", "Record", Role::Surface);
        record.button.add_css_class("mp-go");
        let s = Rc::clone(&links.scrcpy);
        record.button.connect_clicked(move |_| s.camera.toggle_recording());
        let kept = pixel::group();
        let recording = OptRows::new(&kept, links, StageMode::Camera);
        let held_note = hint("Lens, orientation, aspect ratio, zoom and light stay as they are until the recording stops.");
        let last = LastTakeStrip::new(links.env.ctx());
        let record_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
        for w in [title.upcast_ref::<gtk::Widget>(), record.button.upcast_ref(), held_note.upcast_ref(), kept.upcast_ref(), last.root.upcast_ref()] {
            record_box.append(w);
        }

        let go = go_button(StageMode::Camera, links);
        for w in [
            head.root.upcast_ref::<gtk::Widget>(),
            lens_box.upcast_ref(),
            turn_box.upcast_ref(),
            aspect_box.upcast_ref(),
            quality_box.upcast_ref(),
            zoom_box.upcast_ref(),
            light.button.upcast_ref(),
            well(&panel).upcast_ref(),
            rows.upcast_ref(),
            record_box.upcast_ref(),
            go.button.upcast_ref(),
        ] {
            col.append(w);
        }
        let held = [lens_box.upcast(), turn_box.upcast(), zoom_box.upcast()];
        let links = links.clone();
        CameraCard {
            root, links, head, held, lens, turn, physical, aspect, aspect_note, quality, quality_line, zoom, reset, light, webcam, options, take, record,
            recording, held_note, last, go,
        }
    }

    pub fn update(&self, m: &StageModel, phase: &Phase) {
        let mode = StageMode::Camera;
        let s = self.links.env.camera();
        let taking = s.recording.is_some();
        self.head.set(&line_of(mode, phase, m), badge_of(mode, phase, taking), matches!(phase, Phase::Ended(_)));
        self.lens.set(Some(usize::from(s.front)));
        self.turn.set(&TURNS.map(|t| t.1), TURNS.iter().position(|t| t.0 == s.view.orientation));
        self.physical.set_text(&s.physical.map(|d| format!("Physical: {d}°")).unwrap_or_default());
        self.quality.set(&CameraQuality::ALL.map(CameraQuality::title), Some(s.view.quality.index()));
        let note = m.quality.note.clone().filter(|_| m.mode == mode);
        self.quality_line.set_text(&note.unwrap_or_else(|| camera_detail(s.view.quality)));
        self.zoom.set_end(s.most_zoom.unwrap_or(ZOOM.max(s.view.zoom)));
        self.zoom.set(s.view.zoom);
        self.reset.set_visible(s.view.zoom > 1.0);
        for w in &self.held {
            w.set_sensitive(!taking);
        }
        self.aspect.set(&ASPECTS.map(|a| a.1), ASPECTS.iter().position(|a| a.0 == s.aspect));
        self.aspect.root.set_sensitive(!taking);
        self.aspect_note.set_text(s.shape_note.as_deref().unwrap_or(""));
        self.aspect_note.set_visible(s.shape_note.is_some());
        self.light.set(s.light.on, s.light.can, &s.light.words, Some(s.light.help()));
        self.webcam.update(m);
        let options = self.links.env.options_of(mode);
        let is = |id: OptId| options.iter().any(|o| o.id == id && o.on == Some(true));
        let sound = if is(OptId::Microphone) && self.links.env.why_silent().is_none() { "Phone mic" } else { "Muted" };
        self.take.set_text(&format!("{} · {sound}", if is(OptId::RecordMkv) { "MKV" } else { "MP4" }));
        self.recording.set(&kept(options.clone(), true));
        self.options.set(&kept(options, false));
        let role = if taking { Role::Danger } else { Role::Surface };
        self.record.set(if taking { "stop_circle" } else { "radio_button_checked" }, &record_words(s.recording), role);
        self.record.button.set_sensitive(taking || *phase != Phase::NoPhone);
        self.held_note.set_visible(taking);
        self.last.set(self.links.env.last_take());
        let (symbol, words, role) = go_words(mode, phase, false, taking);
        self.go.set(symbol, words, role);
        self.go.button.set_sensitive(*phase != Phase::NoPhone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_says_what_its_button_does() {
        let screen = |p: &Phase, wireless| go_words(StageMode::Screen, p, wireless, false).1;
        assert_eq!(screen(&Phase::Idle, false), "Start Mirror");
        assert_eq!(screen(&Phase::Idle, true), "Start Wireless Mirror");
        assert_eq!(screen(&Phase::Ended("why".into()), false), "Start Mirror");
        // A start can be taken back, and a window of scrcpy's own can be closed from here.
        for p in [Phase::Starting, Phase::Live, Phase::Reconnecting, Phase::Elsewhere("there".into())] {
            assert_eq!(go_words(StageMode::Screen, &p, true, false), (sym::CLOSE, "Stop Mirror", Role::Danger));
        }
        let camera = |p: &Phase, taking| go_words(StageMode::Camera, p, true, taking).1;
        assert_eq!(camera(&Phase::Idle, false), "Start Camera Preview");
        assert_eq!(camera(&Phase::Live, false), "Stop Camera Preview");
        assert_eq!(camera(&Phase::Live, true), "Stop Recording & Camera");
    }

    #[test]
    fn a_card_speaks_for_its_own_mode() {
        let m = StageModel {
            mode: StageMode::Camera,
            route: Some(Route::wifi()),
            note: Some("Allow the camera on your phone".into()),
            ..StageModel::default()
        };
        assert_eq!(line_of(StageMode::Camera, &Phase::Starting, &m), "Allow the camera on your phone");
        assert_eq!(line_of(StageMode::Screen, &Phase::Starting, &m), "Starting");
        // The camera's way over Wi-Fi says nothing about the screen's.
        assert_eq!(line_of(StageMode::Screen, &Phase::Idle, &m), "See and use your phone here");
        let m = StageModel { route: Some(Route::companion()), ..StageModel::default() };
        assert_eq!(line_of(StageMode::Screen, &Phase::Idle, &m), "Basic view over encrypted Wi-Fi");
        let m = StageModel { route: Some(Route::wifi().over("Ethernet")), ..StageModel::default() };
        assert_eq!(line_of(StageMode::Screen, &Phase::Idle, &m), "scrcpy over encrypted Ethernet");
        assert_eq!(line_of(StageMode::Camera, &Phase::Ended("The camera is in use.".into()), &m), "The camera is in use.");
    }

    #[test]
    fn a_badge_shows_only_while_there_is_a_picture() {
        assert_eq!(badge_of(StageMode::Screen, &Phase::Starting, false), None);
        assert_eq!(badge_of(StageMode::Screen, &Phase::Live, false), Some("Live"));
        assert_eq!(badge_of(StageMode::Camera, &Phase::Elsewhere("webcam".into()), false), Some("Streaming"));
        assert_eq!(badge_of(StageMode::Camera, &Phase::Live, true), Some("Recording"));
    }

    #[test]
    fn numbers_of_the_users_own_are_called_custom() {
        assert_eq!(preset_line(&Quality::default()), preset_detail(Preset::Balanced));
        let own = Quality { preset: None, fps: 90, mbps: 12, ..Quality::default() };
        assert_eq!(preset_line(&own), "Custom · 90 fps · 12 Mbit/s");
        assert_eq!(preset_line(&Quality { auto_fps: true, ..own }), "Custom · Auto FPS · 12 Mbit/s");
        assert_eq!(record_words(None), "Record");
        assert!(record_words(Some(Recording { seconds: 65.0, bytes: 0 })).starts_with("Stop Recording · 01:05"));
    }

    #[test]
    fn every_option_has_one_place() {
        let opt = |id| Opt { id, title: "", detail: String::new(), on: None };
        let ids = |v: Vec<Opt>| v.into_iter().map(|o| o.id).collect::<Vec<_>>();
        use OptId::*;
        let camera = || [Microphone, CameraWindow, PreferExternal, RecordMkv, RecordFolder, OpenFolder].map(opt).to_vec();
        assert_eq!(ids(kept(camera(), true)), [Microphone, RecordMkv, RecordFolder, OpenFolder]);
        assert_eq!(ids(kept(camera(), false)), [CameraWindow, PreferExternal]);
        // The screen's list has the recording choices too; they are with the camera's.
        let screen = [StartOnOpen, ScreenOffAtStart, PreferExternal, TrueMouse, RecordMkv, RecordFolder, OpenFolder].map(opt);
        assert_eq!(ids(kept(screen.to_vec(), false)), [StartOnOpen, PreferExternal, TrueMouse]);
    }
}
