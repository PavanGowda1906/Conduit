//! How a phone alert looks: its picture, for the desktop's notifications and the window's, and the
//! card the window draws. The same look and words as on the Mac (`AlertToastView`).
//!
//! Pictures are private like the text: memory only, never logged.

use super::*;
use gtk::cairo;

/// The pictures of an alert: its app's icon, and its own, such as the sender's.
#[derive(Clone, Default)]
pub struct AlertLooks {
    pub app: Option<gdk::Texture>,
    /// Never for a hidden alert.
    pub picture: Option<gdk::Texture>,
}

/// One picture is this wide: the sender's, and the app over its corner.
const SIDE: i32 = 128;
const PERSON: f64 = 112.0;
const BADGE: f64 = 50.0;
/// What stays free around the app in the corner.
const GAP: f64 = 5.0;

impl AlertLooks {
    /// The one picture that stands for the alert, `None` when nothing is known.
    pub fn face(&self) -> Option<gdk::Texture> {
        match &self.picture {
            Some(p) => person_with_app(p, self.app.as_ref()).or_else(|| self.app.clone()),
            None => self.app.clone(),
        }
    }
}

fn surface(t: &gdk::Texture) -> Option<cairo::ImageSurface> {
    let (w, h) = (t.width(), t.height());
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
        return None;
    }
    let stride = w * 4;
    let mut pixels = vec![0u8; (stride * h) as usize];
    t.download(&mut pixels, stride as usize);
    cairo::ImageSurface::create_for_data(pixels, cairo::Format::ARgb32, w, h, stride).ok()
}

/// Fills the path of `cr` with `t`, drawn over the square at `at`.
fn fill_with(cr: &cairo::Context, t: &gdk::Texture, at: f64, side: f64) -> Option<()> {
    let picture = surface(t)?;
    let scale = side / f64::from(t.width().min(t.height()));
    cr.save().ok()?;
    cr.translate(at + (side - f64::from(t.width()) * scale) / 2.0, at + (side - f64::from(t.height()) * scale) / 2.0);
    cr.scale(scale, scale);
    cr.set_source_surface(&picture, 0.0, 0.0).ok()?;
    cr.source().set_filter(cairo::Filter::Best);
    cr.fill().ok()?;
    cr.restore().ok()
}

fn rounded(cr: &cairo::Context, at: f64, side: f64, r: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let end = at + side;
    cr.new_sub_path();
    cr.arc(end - r, at + r, r, -FRAC_PI_2, 0.0);
    cr.arc(end - r, end - r, r, 0.0, FRAC_PI_2);
    cr.arc(at + r, end - r, r, FRAC_PI_2, PI);
    cr.arc(at + r, at + r, r, PI, PI + FRAC_PI_2);
    cr.close_path();
}

/// The sender in a circle, with the app over the corner.
fn person_with_app(person: &gdk::Texture, app: Option<&gdk::Texture>) -> Option<gdk::Texture> {
    let mut canvas = cairo::ImageSurface::create(cairo::Format::ARgb32, SIDE, SIDE).ok()?;
    {
        let cr = cairo::Context::new(&canvas).ok()?;
        cr.arc(PERSON / 2.0, PERSON / 2.0, PERSON / 2.0, 0.0, std::f64::consts::TAU);
        fill_with(&cr, person, 0.0, PERSON)?;
        if let Some(app) = app {
            let at = f64::from(SIDE) - BADGE;
            // Cut out, so that it stands apart on any background.
            cr.set_operator(cairo::Operator::Clear);
            rounded(&cr, at - GAP, BADGE + 2.0 * GAP, 19.0);
            cr.fill().ok()?;
            cr.set_operator(cairo::Operator::Over);
            rounded(&cr, at, BADGE, 14.0);
            fill_with(&cr, app, at, BADGE)?;
        }
    }
    let stride = canvas.stride();
    let pixels = canvas.data().ok()?.to_vec();
    let bytes = glib::Bytes::from_owned(pixels);
    Some(gdk::MemoryTexture::new(SIDE, SIDE, gdk::MemoryFormat::B8g8r8a8Premultiplied, &bytes, stride as usize).upcast())
}

/// "now", or when it reached the phone: an alert can come late.
pub(super) fn time_text(posted_ms: i64, now_ms: i64, clock: impl Fn(i64) -> String) -> String {
    if now_ms.saturating_sub(posted_ms) < 60_000 {
        "now".to_owned()
    } else {
        clock(posted_ms)
    }
}

/// The buttons under the text, the most useful first: what the app offers, else "Open on Phone" (a click on the
/// card does that too), then Dismiss. The code has its own row.
pub(super) fn window_actions(all: &[(String, String)]) -> Vec<&(String, String)> {
    let of_app = |k: &str| k == ACTION_REPLY || k.starts_with(ACTION_PHONE_PREFIX);
    let offers = all.iter().any(|(k, _)| of_app(k));
    all.iter().filter(|(k, _)| of_app(k) || k == ACTION_DISMISS || (k == ACTION_OPEN_PHONE && !offers)).collect()
}

/// The card the window draws. `press` gets the key of what was clicked.
pub(super) fn window_card(plan: &AlertPlan, looks: &AlertLooks, press: Rc<dyn Fn(&str)>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("cg-toast-alert");
    let face = face(plan, looks);
    face.set_valign(gtk::Align::Start);
    row.append(&face);

    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_hexpand(true);
    let label = |s: &str, lines: i32, classes: &[&str]| {
        let l = gtk::Label::new(Some(s));
        l.set_xalign(0.0);
        l.set_use_markup(false);
        l.set_wrap(lines > 1);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l.set_lines(lines);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.set_max_width_chars(44);
        for c in classes {
            l.add_css_class(c);
        }
        l
    };
    let drawn = |s: &str| drawn_text(s, plan.otp.as_deref(), is_private());
    let when = time_text(plan.posted_ms, now_ms(), local_clock);
    col.append(&label(&format!("{} · {when}", plan.app_name), 1, &["cg-caption", "cg-ink-muted", "cg-toast-meta"]));
    let (title, text) = if plan.hidden {
        ("Hidden for privacy", "This app's alerts show without their text here.")
    } else {
        (plan.summary.as_str(), plan.body.as_str())
    };
    if title != plan.app_name {
        col.append(&label(&drawn(title), 2, &["cg-row-title", "cg-ink-strong", "cg-toast-title"]));
    }
    if !text.trim().is_empty() {
        let lines = if plan.otp.is_some() { 2 } else { 4 };
        col.append(&label(&cut(&drawn(text), 400), lines, &["cg-caption", "cg-ink-body", "cg-toast-line"]));
    }
    if let Some(code) = &plan.otp {
        col.append(&code_row(code, &press));
    }
    let actions = window_actions(&plan.actions);
    if !actions.is_empty() {
        let buttons = gtk::FlowBox::new();
        buttons.add_css_class("cg-toast-actions");
        buttons.set_selection_mode(gtk::SelectionMode::None);
        buttons.set_max_children_per_line(4);
        buttons.set_column_spacing(6);
        buttons.set_row_spacing(6);
        buttons.set_halign(gtk::Align::Start);
        buttons.set_margin_top(9);
        for (key, label) in actions {
            let b = gtk::Button::with_label(label);
            if key == ACTION_REPLY && plan.otp.is_none() {
                b.add_css_class("cg-toast-main");
            }
            let (press, key) = (Rc::clone(&press), key.clone());
            b.connect_clicked(move |_| press(&key));
            buttons.append(&b);
            if let Some(cell) = b.parent() {
                cell.set_focusable(false);
            }
        }
        col.append(&buttons);
    }
    row.append(&col);

    let click = gtk::GestureClick::new();
    click.connect_released(move |g, n, _, _| {
        if n == 1 {
            g.set_state(gtk::EventSequenceState::Claimed);
            press(ACTION_DEFAULT);
        }
    });
    row.add_controller(click);
    // The toast's own close button belongs beside the first line, not in the middle of a tall card.
    row.connect_map(|r| {
        let last = r.parent().and_then(|p| p.last_child());
        if let Some(close) = last.filter(|w| w.has_css_class("circular")) {
            close.set_valign(gtk::Align::Start);
        }
    });
    row
}

fn code_row(code: &str, press: &Rc<dyn Fn(&str)>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("cg-toast-code");
    row.set_margin_top(9);
    let digits = gtk::Label::new(Some(&drawn_code(code, is_private())));
    digits.add_css_class("cg-toast-digits");
    digits.set_xalign(0.0);
    digits.set_hexpand(true);
    row.append(&digits);
    let copy = gtk::Button::with_label("Copy");
    copy.add_css_class("cg-toast-main");
    copy.set_valign(gtk::Align::Center);
    copy.update_property(&[gtk::accessible::Property::Label("Copy the code")]);
    let press = Rc::clone(press);
    copy.connect_clicked(move |_| press(ACTION_COPY_OTP));
    row.append(&copy);
    row
}

fn face(plan: &AlertPlan, looks: &AlertLooks) -> gtk::Widget {
    if let Some(t) = looks.face() {
        let i = gtk::Image::from_paintable(Some(&t));
        i.set_pixel_size(if looks.picture.is_some() { 48 } else { 42 });
        i.add_css_class("cg-toast-face");
        i.set_overflow(gtk::Overflow::Hidden);
        return i.upcast();
    }
    if design::mac::enabled() {
        let tile = design::mac::AppTile::new(42);
        if plan.hidden {
            tile.set_symbol(design::mac::ic::LOCK, design::mac::Plate::Gray);
        } else {
            tile.set_letter(&plan.app_name);
        }
        return tile.upcast();
    }
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    tile.set_size_request(42, 42);
    let glyph = design::icon(if plan.hidden { sym::LOCK } else { sym::ALERTS }, 20, plan.hidden);
    tile.append(&glyph);
    centre_in_tile(&tile, &glyph);
    tile.upcast()
}

/// At most `max` characters: a label need not measure a whole mail.
fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", s[..end].trim_end()),
        None => s.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &[&str]) -> Vec<(String, String)> {
        list.iter().map(|k| ((*k).to_owned(), String::new())).collect()
    }

    fn row(list: &[&str]) -> Vec<String> {
        window_actions(&keys(list)).into_iter().map(|(k, _)| k.clone()).collect()
    }

    #[test]
    fn the_window_offers_what_the_app_does_and_then_dismiss() {
        assert_eq!(row(&["default", "copy-otp", "reply", "act:1", "open-phone", "dismiss"]), ["reply", "act:1", "dismiss"]);
        assert_eq!(row(&["default", "open-phone", "dismiss"]), ["open-phone", "dismiss"]);
        assert_eq!(row(&["default", "copy-otp", "dismiss"]), ["dismiss"]);
    }

    #[test]
    fn a_late_alert_says_when_it_came() {
        let clock = |ms: i64| format!("at {ms}");
        assert_eq!(time_text(100_000, 159_999, clock), "now");
        assert_eq!(time_text(100_000, 160_000, clock), "at 100000");
        assert_eq!(time_text(200_000, 160_000, clock), "now", "the phone's clock can be ahead");
    }

    #[test]
    fn long_text_is_cut_between_characters() {
        assert_eq!(cut("äöü", 3), "äöü");
        assert_eq!(cut("äö üx", 3), "äö…");
    }
}
