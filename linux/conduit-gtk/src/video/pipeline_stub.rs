//! Stand-in when the app is built without the `wireless-video` feature: the same API, and an
//! honest message instead of a picture.

use super::{AccessUnit, Codec, Event, Options, Screen, Stats, VideoFormat};
use gtk::prelude::*;
use gtk::{gdk, glib};

pub fn prewarm() {}

pub fn stop_all() {}

#[derive(Clone)]
pub struct Input;

impl Input {
    pub fn push(&self, _unit: AccessUnit) {}
}

pub struct Pipeline {
    screen: Screen,
}

impl Pipeline {
    pub fn new(_codec: Codec, _options: Options, on_event: impl Fn(Event) + 'static) -> Pipeline {
        glib::idle_add_local_once(move || {
            on_event(Event::Failed("This build has no video decoder (cargo feature \"wireless-video\")".to_owned()));
        });
        Pipeline { screen: Screen::default() }
    }

    pub fn input(&self) -> Input {
        Input
    }

    pub fn paintable(&self) -> gdk::Paintable {
        self.screen.clone().upcast()
    }

    pub fn reset(&self, _codec: Codec, _keep_picture: bool) {}

    pub fn format(&self) -> Option<VideoFormat> {
        None
    }

    pub fn snapshot(&self) -> Option<gdk::Texture> {
        None
    }

    pub fn stats(&self) -> Stats {
        Stats::default()
    }
}
