//! The quality popover: one choice for most people, the three numbers behind it for the rest.

use super::model::{camera_detail, preset_detail, Cb, Quality, QualityEdit, StageActions, StageMode, StageModel};
use super::popovers::{column, heading, own, wrapped, Choices, OptionRow, Panel};
use super::glyph;
use crate::design::widgets::{set_accessible_label, text};
use crate::scrcpy_ui::prefs::CameraQuality;
use adw::prelude::*;
use conduit_scrcpy::config::{Preset, VideoCodec};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const CODECS: [(VideoCodec, &str); 2] = [(VideoCodec::H264, "H.264"), (VideoCodec::H265, "H.265")];

/// The advanced values: frame rate, bit rate, codec.
struct Advanced {
    root: gtk::Revealer,
    fps_box: gtk::Box,
    fps: RefCell<Option<(Vec<u32>, Choices)>>,
    rate: gtk::Scale,
    rate_value: gtk::Label,
    codec: Choices,
    codec_row: gtk::Box,
    quiet: Rc<Cell<bool>>,
    /// The user's new bit rate, until the thumb rests.
    pending: Rc<RefCell<Option<gtk::glib::SourceId>>>,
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

fn label_row(name: &str) -> (gtk::Box, gtk::Label) {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let l = text(name, &["cg-label", "cg-ink-body"]);
    l.set_hexpand(true);
    let v = text("", &["cg-label", "cg-ink-strong", "cm-tnum"]);
    b.append(&l);
    b.append(&v);
    (b, v)
}

impl QualityPanel {
    pub fn new(m: &StageModel, a: &StageActions) -> QualityPanel {
        let root = column();
        let head = heading("Quality");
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

/// Where the bit rate slider goes when the model says `saved`: nowhere while the user's own new value
/// is still on its way, or when the thumb is there already.
fn rate_to_show(saved: u32, pending: bool, thumb: f64) -> Option<u32> {
    (!pending && thumb.round() != f64::from(saved)).then_some(saved)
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
        let (rate_head, rate_value) = label_row("Bit rate");
        rate_head.set_margin_top(18);
        let (lo, hi) = q.mbps_range;
        let rate = gtk::Scale::with_range(gtk::Orientation::Horizontal, f64::from(lo), f64::from(hi.max(lo + 1)), 1.0);
        rate.add_css_class(own("cm-scale", "mac-slider"));
        rate.set_draw_value(false);
        rate.set_margin_top(2);
        set_accessible_label(&rate, "Bit rate in megabits per second", false);
        let codec_row = gtk::Box::new(gtk::Orientation::Vertical, 8);
        codec_row.set_margin_top(14);
        codec_row.append(&label_row("Codec").0);
        let f = Rc::clone(&edit);
        let codec = Choices::new(&CODECS.map(|c| c.1.to_owned()), "Codec", move |i| f(QualityEdit::Codec(CODECS[i.min(1)].0)));
        codec_row.append(&codec.root);
        for w in [fps_head.upcast_ref::<gtk::Widget>(), fps_box.upcast_ref(), rate_head.upcast_ref(), rate.upcast_ref(), codec_row.upcast_ref()] {
            body.append(w);
        }
        let root = gtk::Revealer::new();
        root.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        root.set_transition_duration(200);
        root.set_child(Some(&body));
        let quiet = Rc::new(Cell::new(false));
        // The label follows the thumb; the stream only changes when it comes to rest.
        let pending: Rc<RefCell<Option<gtk::glib::SourceId>>> = Rc::default();
        // The label starts with the slider's lowest value, which may be the right one.
        rate_value.set_text(&format!("{} Mbit/s", rate.value().round()));
        {
            let (q, f, v) = (Rc::clone(&quiet), Rc::clone(&edit), rate_value.clone());
            let pending = Rc::clone(&pending);
            rate.connect_value_changed(move |s| {
                let mbps = s.value().round().max(1.0) as u32;
                v.set_text(&format!("{mbps} Mbit/s"));
                if q.get() {
                    return;
                }
                if let Some(id) = pending.take() {
                    id.remove();
                }
                let (f, slot) = (Rc::clone(&f), Rc::clone(&pending));
                pending.replace(Some(gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
                    slot.take();
                    f(QualityEdit::Mbps(mbps));
                })));
            });
        }
        Advanced { root, fps_box, fps: RefCell::new(None), rate, rate_value, codec, codec_row, quiet, pending, edit }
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
            row.set(choices.iter().position(|v| *v == q.fps));
        }
        self.quiet.set(true);
        if let Some(mbps) = rate_to_show(q.mbps, self.pending.borrow().is_some(), self.rate.value()) {
            self.rate.set_value(f64::from(mbps));
            self.rate_value.set_text(&format!("{mbps} Mbit/s"));
        }
        self.quiet.set(false);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bit_rate_slider_stays_under_the_pointer() {
        assert_eq!(rate_to_show(8, true, 17.0), None, "the user is dragging");
        assert_eq!(rate_to_show(8, false, 17.0), Some(8));
        assert_eq!(rate_to_show(8, false, 8.3), None);
    }
}
