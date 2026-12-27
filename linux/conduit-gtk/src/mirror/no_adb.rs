//! "Try the no-adb mirror (beta)" above the cards while the phone is linked over Wi-Fi (`noAdbMirrorRow` of
//! the Mac's `MirrorCameraView.swift`). Conduit takes the basic view by itself when adb is missing; this
//! starts it by hand, also to compare.

use super::controller::Controller;
use super::parts::hint;
use crate::design::icon::sym;
use crate::design::widgets::pixel::{PillButton, Role};
use crate::state::StateData;
use conduit_ffi::ActiveRoute;
use gtk::prelude::*;
use std::rc::Rc;

/// The link is up, and goes over Wi-Fi.
fn offered(d: &StateData) -> bool {
    d.is_active() && matches!(d.session.route, ActiveRoute::Wifi { .. })
}

pub(super) struct NoAdbRow {
    pub root: gtk::Box,
    button: gtk::Button,
}

impl NoAdbRow {
    pub fn new(controller: &Rc<Controller>) -> NoAdbRow {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let button = PillButton::new(sym::SCREEN, "Try the no-adb mirror (beta)", Role::Tonal).button;
        button.set_halign(gtk::Align::Start);
        let c = Rc::downgrade(controller);
        button.connect_clicked(move |_| {
            if let Some(c) = c.upgrade() {
                c.start_basic();
            }
        });
        let words = hint("Live touch, scrolling and typing from this computer's keyboard. Needs Conduit Input on the phone for control.");
        words.set_valign(gtk::Align::Center);
        words.set_hexpand(true);
        root.append(&button);
        root.append(&words);
        root.set_visible(false);
        NoAdbRow { root, button }
    }

    pub fn update(&self, d: &StateData, controller: &Controller) {
        self.root.set_visible(offered(d));
        self.button.set_sensitive(!controller.is_basic());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_ffi::ConnState;

    #[test]
    fn it_is_offered_on_a_wifi_link_only() {
        let wifi = ActiveRoute::Wifi { host: "192.0.2.1".into(), port: 27777 };
        let of = |state, route: &ActiveRoute| {
            let mut d = StateData::default();
            d.session.state = state;
            d.session.route = route.clone();
            offered(&d)
        };
        assert!(of(ConnState::Active, &wifi));
        assert!(!of(ConnState::Active, &ActiveRoute::Usb));
        assert!(!of(ConnState::Reconnecting, &wifi));
    }
}
