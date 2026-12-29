//! The basic view by hand, among the options of the phone's screen (`noAdbMirrorRow` of the Mac's
//! `MirrorCameraView.swift`). Start takes it by itself when the full one isn't possible.

use super::controller::Controller;
use super::parts::hint;
use crate::design::widgets::pixel::{PillButton, Role};
use crate::state::StateData;
use conduit_ffi::ActiveRoute;
use gtk::prelude::*;
use std::rc::Rc;

/// The link is up and goes over Wi-Fi, and Start would open the full view.
fn offered(d: &StateData, basic: bool) -> bool {
    d.is_active() && matches!(d.session.route, ActiveRoute::Wifi { .. }) && !basic
}

pub(super) struct NoAdbRow {
    pub root: gtk::Box,
    button: gtk::Button,
}

impl NoAdbRow {
    pub fn new(controller: &Rc<Controller>) -> NoAdbRow {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let button = PillButton::new("", "Open the basic view (beta)", Role::Surface).button;
        button.set_halign(gtk::Align::Start);
        let c = Rc::downgrade(controller);
        button.connect_clicked(move |_| {
            if let Some(c) = c.upgrade() {
                c.start_basic();
            }
        });
        root.append(&button);
        root.append(&hint("Works without Android's debugging. To use the phone in it, allow Control from the computer there, in Conduit › Setup."));
        root.set_visible(false);
        NoAdbRow { root, button }
    }

    /// `basic`: the basic view is what Start opens now.
    pub fn update(&self, d: &StateData, basic: bool, controller: &Controller) {
        self.root.set_visible(offered(d, basic));
        self.button.set_sensitive(!controller.is_basic());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_ffi::ConnState;

    #[test]
    fn it_is_offered_where_start_opens_the_full_view_over_wifi() {
        let wifi = ActiveRoute::Wifi { host: "192.0.2.1".into(), port: 27777 };
        let of = |state, route: &ActiveRoute, basic| {
            let mut d = StateData::default();
            d.session.state = state;
            d.session.route = route.clone();
            offered(&d, basic)
        };
        assert!(of(ConnState::Active, &wifi, false));
        assert!(!of(ConnState::Active, &wifi, true), "Start opens it already");
        assert!(!of(ConnState::Active, &ActiveRoute::Usb, false));
        assert!(!of(ConnState::Reconnecting, &wifi, false));
    }
}
