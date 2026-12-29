//! The quality popover: one choice for most people, the three numbers behind it for the rest.

use super::model::{camera_detail, preset_detail, Cb, Quality, QualityEdit, StageActions, StageMode, StageModel};
use super::popovers::{column, heading, label_row, own, wrapped, Choices, OptionRow, Panel, Slider};
use super::glyph;
use crate::design::widgets::{set_accessible_label, text};
use crate::scrcpy_ui::prefs::CameraQuality;
use adw::prelude::*;
use conduit_scrcpy::config::{Preset, VideoCodec};
use std::cell::RefCell;
use std::rc::Rc;

pub(super) const CODECS: [(VideoCodec, &str); 2] = [(VideoCodec::H264, "H.264"), (VideoCodec::H265, "H.265")];

pub(super) const RATE: &str = "Bit rate (Mbit/s)";
pub(super) const RATE_NAME: &str = "Bit rate in megabits per second";

pub(super) fn rate_words(v: f64) -> String {
    format!("{v:.0}")
}

/// Lowest, highest and step of the bit rate slider.
pub(super) fn rate_range(q: &Quality) -> (f64, f64, f64) {
    (f64::from(q.mbps_range.0), f64::from(q.mbps_range.1), 1.0)
}

/// The advanced values: frame rate, bit rate, codec.
struct Advanced {
    root: gtk::Revealer,
    fps_box: gtk::Box,
    fps: RefCell<Option<(Vec<u32>, Choices)>>,
    rate: Slider,
    codec: Choices,
    codec_row: gtk::Box,
    edit: Cb<QualityEdit>,
}

/// See the module docs.
pub struct QualityPanel {
    root: gtk::Box,
    mode: StageMode,
    presets: Vec<(QualityEdit, OptionRow)>,
    advanced: Option<Advanced>,
    note: gtk::Label,
}

impl QualityPanel {
    pub fn new(m: &StageModel, a: &StageActions) -> QualityPanel {
        let root = column();
        let head = heading("Picture quality");
        head.set_margin_bottom(6);
        head.set_margin_start(10);
        root.append(&head);
        let edit = Rc::clone(&a.quality);
        let choices: Vec<(QualityEdit, &str, String)> = match m.mode {
            StageMode::Screen => Preset::USER_CHOICES.iter().map(|p| (QualityEdit::Preset(*p), p.title(), preset_detail(*p))).collect(),
            StageMode::Camera => CameraQuality::ALL.iter().map(|q| (QualityEdit::Camera(*q), q.title(), camera_detail(*q))).collect(),
        };
        let mut presets = Vec::new();
        for (e, title, detail) in choices {
            let f = Rc::clone(&edit);
            let r = OptionRow::new(title, &detail, move || f(e));
            root.append(&r.root);
            presets.push((e, r));
        }
        let advanced = (m.mode == StageMode::Screen).then(|| {
            let adv = Advanced::new(&m.quality, edit);
            let toggle = gtk::ToggleButton::new();
            toggle.add_css_class(own("cm-option", "mac-pick"));
            toggle.set_margin_top(4);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let l = text("Advanced", &["cg-label", "cg-ink-body"]);
            l.set_hexpand(true);
            row.append(&l);
            let arrow = glyph("expand_more", 18, false);
            row.append(&arrow);
            toggle.set_child(Some(&row));
            set_accessible_label(&toggle, "Advanced", false);
            let rev = adv.root.clone();
            toggle.connect_toggled(move |t| {
                rev.set_reveal_child(t.is_active());
                row.remove(&row.last_child().unwrap_or_else(|| arrow.clone()));
                row.append(&glyph(if t.is_active() { "expand_less" } else { "expand_more" }, 18, false));
            });
            // A custom choice lives in there, so it starts open.
            toggle.set_active(m.quality.preset.is_none());
            root.append(&toggle);
            root.append(&adv.root);
            adv
        });
        let note = wrapped("", &["cg-caption", "cg-ink-muted"]);
        note.set_margin_top(12);
        note.set_margin_start(10);
        note.set_margin_end(10);
        root.append(&note);
        let p = QualityPanel { root, mode: m.mode, presets, advanced, note };
        p.update(m);
        p
    }
}

impl Advanced {
    fn new(q: &Quality, edit: Cb<QualityEdit>) -> Advanced {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.set_margin_start(10);
        body.set_margin_end(10);
        let (fps_head, _) = label_row("Frame rate");
        fps_head.set_margin_top(8);
        let fps_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        fps_box.set_margin_top(8);
        let f = Rc::clone(&edit);
        let rate = Slider::new(RATE, RATE_NAME, rate_range(q), rate_words, move |v| f(QualityEdit::Mbps(v as u32)));
        rate.root.set_margin_top(18);
        let codec_row = gtk::Box::new(gtk::Orientation::Vertical, 8);
        codec_row.set_margin_top(14);
        codec_row.append(&label_row("Codec").0);
        let f = Rc::clone(&edit);
        let codec = Choices::new(&CODECS.map(|c| c.1.to_owned()), "Codec", move |i| f(QualityEdit::Codec(CODECS[i.min(1)].0)));
        codec_row.append(&codec.root);
        for w in [fps_head.upcast_ref::<gtk::Widget>(), fps_box.upcast_ref(), rate.root.upcast_ref(), codec_row.upcast_ref()] {
            body.append(w);
        }
        let root = gtk::Revealer::new();
        root.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        root.set_transition_duration(200);
        root.set_child(Some(&body));
        Advanced { root, fps_box, fps: RefCell::new(None), rate, codec, codec_row, edit }
    }

    fn update(&self, q: &Quality) {
        let mut fps = self.fps.borrow_mut();
        if fps.as_ref().is_none_or(|(c, _)| *c != q.fps_choices) {
            while let Some(w) = self.fps_box.first_child() {
                self.fps_box.remove(&w);
            }
            let labels: Vec<String> = q.fps_choices.iter().map(u32::to_string).collect();
            let (f, values) = (Rc::clone(&self.edit), q.fps_choices.clone());
            let row = Choices::new(&labels, "Frame rate", move |i| {
                if let Some(v) = values.get(i) {
                    f(QualityEdit::Fps(*v));
                }
            });
            self.fps_box.append(&row.root);
            *fps = Some((q.fps_choices.clone(), row));
        }
        if let Some((choices, row)) = &*fps {
            row.set(choices.iter().position(|v| *v == q.fps && !q.auto_fps));
        }
        self.rate.set(f64::from(q.mbps));
        self.codec.set(CODECS.iter().position(|c| c.0 == q.codec));
        self.codec_row.set_visible(q.codec_choice);
    }
}

impl Panel for QualityPanel {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn update(&self, m: &StageModel) {
        let q = &m.quality;
        for (e, r) in &self.presets {
            r.set(match e {
                QualityEdit::Preset(p) => q.preset == Some(*p),
                QualityEdit::Camera(c) => self.mode == StageMode::Camera && q.camera == *c,
                _ => false,
            });
        }
        if let Some(a) = &self.advanced {
            a.update(q);
        }
        self.note.set_text(q.note.as_deref().unwrap_or(""));
        self.note.set_visible(q.note.is_some());
    }
}
