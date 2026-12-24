//! No phone paired yet: what to do, and the two ways to do it. Home shows it on the first start,
//! Settings in the place of the list of phones.

use crate::design::mac::{self, ic, Kind, List, Row};
use crate::design::widgets::text;
use crate::state::{Changes, PairingActivity, StateData};
use crate::ui::{pairing, Ctx};
use conduit_ffi::UsbPhoneState;
use gtk::prelude::*;

const LEAD: &str = "Pair once with a QR code or a short code. After that Conduit connects over USB or encrypted Wi-Fi \
                    by itself, with no account and no server.";
const STEPS: [(&str, &str); 3] = [
    ("Open Conduit on the phone", "The phone and this computer must be on the same network."),
    ("Tap Pair and scan the code", "Without a network, use a code over the USB cable."),
    ("Compare the numbers", "Both screens show the same six digits."),
];

/// The sentence under the heading.
fn lead(d: &StateData) -> &'static str {
    match &d.paired {
        None => "Reading the pairing key from your keyring.",
        _ if d.pairing != PairingActivity::Idle => "Pairing in progress. Follow the steps on the phone.",
        _ if d.usb.state == UsbPhoneState::Present => {
            "A phone with Conduit is plugged in over USB. Pair it once and it connects by itself."
        }
        _ => LEAD,
    }
}

/// The card with the buttons, and the three steps under it.
pub fn build(ctx: &Ctx) -> gtk::Widget {
    super::style::install();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 16);
    let c = mac::card_padded(18);
    let heading = mac::title("Pair your phone");
    heading.set_accessible_role(gtk::AccessibleRole::Heading);
    c.append(&heading);
    let words = mac::wrapped(mac::muted(LEAD));
    words.set_margin_top(4);
    c.append(&words);
    let qr = mac::primary("Show QR code", Some(ic::PHONE));
    let code = mac::button("Use a code", Some(ic::KEYBOARD), Kind::Normal);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_top(14);
    row.append(&qr);
    row.append(&code);
    c.append(&row);
    root.append(&c);
    let steps = List::new();
    for (i, (what, how)) in STEPS.iter().enumerate() {
        let n = text(&(i + 1).to_string(), &["ms-step", "mac-tnum"]);
        n.set_xalign(0.5);
        steps.add(&Row::new(what).subtitle(how).wrap().leading(&n));
    }
    root.append(&steps.root);

    let c = ctx.clone();
    qr.connect_clicked(move |_| pairing::present_qr(&c));
    let c = ctx.clone();
    code.connect_clicked(move |_| pairing::present_code(&c));
    let (qr, code, words) = (qr.downgrade(), code.downgrade(), words.downgrade());
    let id = ctx.state.listen(move |d, ch| {
        if !ch.contains(Changes::PAIRING | Changes::USB) {
            return;
        }
        let ready = d.paired.is_some() && d.pairing == PairingActivity::Idle;
        for b in [&qr, &code].into_iter().filter_map(|b| b.upgrade()) {
            b.set_sensitive(ready);
        }
        if let Some(l) = words.upgrade() {
            l.set_text(lead(d));
        }
    });
    let state = std::rc::Rc::clone(&ctx.state);
    root.connect_destroy(move |_| state.unlisten(id));
    root.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_what_is_known() {
        let mut d = StateData::default();
        assert!(lead(&d).starts_with("Reading"));
        d.paired = Some(None);
        assert_eq!(lead(&d), LEAD);
        d.usb.state = UsbPhoneState::Present;
        assert!(lead(&d).contains("plugged in"));
        d.pairing = PairingActivity::Pairing;
        assert!(lead(&d).starts_with("Pairing in progress"));
    }
}
