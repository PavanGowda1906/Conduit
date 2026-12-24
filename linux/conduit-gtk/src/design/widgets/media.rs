//! MediaCard: the phone's now-playing session with artwork, title, artist, a 16px progress
//! pill and transport buttons. Fed only from live media telemetry; with nothing playing the
//! caller hides it or shows an EmptyState.

use super::controls::{icon_button, progress_bar};
use super::{deco_icon, set_accessible_label, text};
use crate::design::tokens::icons;
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    Previous,
    PlayPause,
    Next,
}

/// `m:ss`, or `h:mm:ss` from one hour.
pub fn format_time(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Fraction played, `0..=1`; zero when the duration is unknown.
pub fn fraction(position_ms: u64, duration_ms: u64) -> f64 {
    if duration_ms == 0 {
        return 0.0;
    }
    (position_ms as f64 / duration_ms as f64).clamp(0.0, 1.0)
}

type ActionCallbacks = RefCell<Vec<Box<dyn Fn(MediaAction)>>>;

/// Artwork edge in px (16px corners).
pub const ARTWORK_PX: i32 = 96;

pub struct MediaCard {
    pub root: gtk::Box,
    art_stack: gtk::Stack,
    picture: gtk::Picture,
    title: gtk::Label,
    artist: gtk::Label,
    progress: gtk::ProgressBar,
    elapsed: gtk::Label,
    total: gtk::Label,
    play: gtk::Button,
    callbacks: ActionCallbacks,
}

impl MediaCard {
    pub fn new() -> Rc<MediaCard> {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        root.add_css_class("cg-card");

        let art = gtk::Box::new(gtk::Orientation::Vertical, 0);
        art.add_css_class("cg-artwork");
        art.set_overflow(gtk::Overflow::Hidden);
        art.set_size_request(ARTWORK_PX, ARTWORK_PX);
        art.set_valign(gtk::Align::Center);
        let art_stack = gtk::Stack::new();
        art_stack.set_vexpand(true);
        let placeholder = deco_icon(icons::ARTWORK, None);
        placeholder.add_css_class("cg-artwork-placeholder");
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_alternative_text(Some("Album artwork"));
        art_stack.add_named(&placeholder, Some("none"));
        art_stack.add_named(&picture, Some("art"));
        art.append(&art_stack);

        let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        col.set_hexpand(true);
        col.set_valign(gtk::Align::Center);
        let overline = text("Now playing", &["cg-label", "cg-variant"]);
        let title = text("", &["cg-body", "cg-title-label"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let artist = text("", &["cg-body", "cg-variant"]);
        artist.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let progress = progress_bar();
        progress.set_margin_top(6);
        let times = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let elapsed = text("0:00", &["cg-label", "cg-numeric", "cg-variant"]);
        elapsed.set_hexpand(true);
        let total = text("", &["cg-label", "cg-numeric", "cg-variant"]);
        times.append(&elapsed);
        times.append(&total);
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let prev = icon_button(icons::PREVIOUS, "Previous track");
        let play = icon_button(icons::PLAY, "Play");
        play.remove_css_class("flat");
        play.add_css_class("cg-pill");
        play.add_css_class("cg-primary");
        let next = icon_button(icons::NEXT, "Next track");
        controls.append(&prev);
        controls.append(&play);
        controls.append(&next);
        for w in [&overline, &title, &artist] {
            col.append(w);
        }
        col.append(&progress);
        col.append(&times);
        col.append(&controls);
        root.append(&art);
        root.append(&col);

        let card = Rc::new(MediaCard {
            root,
            art_stack,
            picture,
            title,
            artist,
            progress,
            elapsed,
            total,
            play: play.clone(),
            callbacks: RefCell::default(),
        });
        for (b, action) in [
            (prev, MediaAction::Previous),
            (play, MediaAction::PlayPause),
            (next, MediaAction::Next),
        ] {
            let weak = Rc::downgrade(&card);
            b.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    for f in c.callbacks.borrow().iter() {
                        f(action);
                    }
                }
            });
        }
        card
    }

    pub fn set_track(&self, title: &str, artist: &str) {
        self.title.set_text(title);
        self.artist.set_text(artist);
        self.artist.set_visible(!artist.is_empty());
    }

    /// Live artwork, or `None` for the placeholder.
    pub fn set_artwork(&self, texture: Option<&gtk::gdk::Texture>) {
        match texture {
            Some(t) => {
                self.picture.set_paintable(Some(t));
                self.art_stack.set_visible_child_name("art");
            }
            None => {
                self.picture.set_paintable(None::<&gtk::gdk::Paintable>);
                self.art_stack.set_visible_child_name("none");
            }
        }
    }

    pub fn set_playing(&self, playing: bool) {
        let (icon, label) = if playing {
            (icons::PAUSE, "Pause")
        } else {
            (icons::PLAY, "Play")
        };
        self.play.set_icon_name(icon);
        set_accessible_label(&self.play, label, true);
    }

    /// Position and duration; a zero duration hides the total and empties the bar.
    pub fn set_progress(&self, position_ms: u64, duration_ms: u64) {
        self.progress.set_fraction(fraction(position_ms, duration_ms));
        self.elapsed.set_text(&format_time(position_ms));
        self.total.set_text(&if duration_ms > 0 {
            format_time(duration_ms)
        } else {
            String::new()
        });
    }

    pub fn connect_action(&self, f: impl Fn(MediaAction) + 'static) {
        self.callbacks.borrow_mut().push(Box::new(f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_fractions() {
        assert_eq!(format_time(0), "0:00");
        assert_eq!(format_time(65_400), "1:05");
        assert_eq!(format_time(3_725_000), "1:02:05");
        assert_eq!(fraction(5, 0), 0.0);
        assert_eq!(fraction(50, 100), 0.5);
        assert_eq!(fraction(500, 100), 1.0);
    }
}
