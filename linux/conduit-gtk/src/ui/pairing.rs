//! Pairing: the QR dialog (this computer listens, the phone scans) and the code dialog (the
//! phone shows a `conduit://pair` code, this computer dials it, over USB through a temporary
//! `adb -s <serial> forward`). Ports `PairingController.swift` and `PairingQRPanel.swift`.
//!
//! * QR: `start_pairing_session` binds an ephemeral P-256 listener on the chosen private IPv4
//!   interface; the URI is rendered with the `qrcode` crate into a `gdk::MemoryTexture`. The
//!   result is stored only if this attempt is still current and not cancelled (F-01), then the
//!   SAS is shown and the client is rebuilt (`session::after_pairing`).
//! * Every core call runs on the hub runtime; the session key moves straight into a
//!   `Zeroizing` buffer inside that task and is never held by GTK widgets.
//! * The pairing URI holds a one-time token: it is shown and copied on request, never logged.
//!
//! # Look (Lens)
//!
//! Both dialogs carry their own [`AmbientLayer`], so their glass refracts a backdrop of their
//! own whatever the window behind them does. The QR dialog is a two-column composition: a step
//! rail, a display headline and the actions on the left; on the right the hero, a plain glass
//! tile (this computer shows the code, so the tile is not drawn as a phone) that presents the
//! QR code on a white card and a sans tabular-figure countdown, then the verification digits (SAS) in
//! Google Sans Code under a check orb that springs in. Problems replace the code with an honest
//! orb and a way out (try again, or pair over USB with a code). Below 800 sp the hero shrinks,
//! below 700 sp the columns stack. The few classes this needs that the design system does not
//! have (`cg-pair-*`) live in a small provider at the bottom of this file.

use crate::client::error_text;
use crate::design::material::GlassSurface;
use crate::design::tokens::{concentric, shape, space, MONO_STACK};
use crate::design::widgets::lens::{action_pill, link_button, PillKind};
use crate::design::widgets::set_accessible_label;
use crate::design::{icon, mac, motion, AmbientLayer, GlassVariant};
use crate::session;
use crate::state::{route_badge, Changes, PairedSummary, PairingActivity};
use crate::ui::mac::glyph;
use crate::ui::Ctx;
use conduit_ffi::{
    parse_pairing_uri, start_pairing_session_on_port, ConnState, PairingSessionHandle, PREFERRED_PAIRING_PORT,
};
use conduit_platform::firewall::{self, Firewall};
use conduit_platform::lan::{pairing_interfaces, LocalInterfaceEndpoint};
use conduit_platform::secrets::{PairedDevice, SecretStore};
use adw::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

/// Seconds a QR code stays valid (`PAIRING_TTL_SECS` in the core).
const QR_TTL_SECS: u32 = 120;
const ADB_FORWARD_TIMEOUT: Duration = Duration::from_secs(4);

/// QR picture side at full size and in the compact layout (px).
const QR_SIDE: i32 = 236;
const QR_SIDE_COMPACT: i32 = 176;
/// Corner radius of the hero tile (a glass tile, not a phone).
const TILE_RADIUS: f32 = shape::XL_INCREASED;
/// Padding of the hero slab and of the white QR card inside it.
const SLAB_PAD: i32 = 22;
const CARD_PAD: i32 = 14;
/// Dialog width below which the hero shrinks, and below which the columns stack (sp).
/// The two-column compact layout needs about 670 px (copy column with its action row, the
/// gap, the compact hero and the margins), so it stacks below 700 sp: a narrower side-by-side
/// layout made the content wider than the dialog ("ConduitAmbientLayer exceeds AdwDialog
/// width").
const COMPACT_SP: f64 = 800.0;
const STACKED_SP: f64 = 700.0;
/// The success orb and the accent bead inside it (px).
const ORB: i32 = 100;
const BEAD: i32 = 64;

thread_local! {
    /// The open QR flow: the one strong owner while its dialog is shown (cleared on close).
    static OPEN_FLOW: RefCell<Option<Rc<QrFlow>>> = const { RefCell::new(None) };
    static CSS_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

// ---------------------------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------------------------

/// Renders `data` as an RGB QR image: (pixels, side length). 4-module quiet zone, `scale` px per
/// module, dark modules black on white.
pub fn qr_rgb(data: &str, scale: usize) -> Option<(Vec<u8>, usize)> {
    let code = qrcode::QrCode::with_error_correction_level(data.as_bytes(), qrcode::EcLevel::M).ok()?;
    let modules = code.width();
    let colors = code.to_colors();
    let quiet = 4;
    let side = (modules + 2 * quiet) * scale;
    let mut px = vec![0xffu8; side * side * 3];
    for (i, c) in colors.iter().enumerate() {
        if *c != qrcode::Color::Dark {
            continue;
        }
        let (mx, my) = (i % modules, i / modules);
        for dy in 0..scale {
            let y = (my + quiet) * scale + dy;
            let row = y * side * 3;
            for dx in 0..scale {
                let x = (mx + quiet) * scale + dx;
                let o = row + x * 3;
                px[o..o + 3].copy_from_slice(&[0, 0, 0]);
            }
        }
    }
    Some((px, side))
}

/// `m:ss`.
pub fn countdown_text(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// This computer's name as the phone will list it.
pub fn host_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Linux PC".to_owned())
}

/// Splits a SAS for display: visible characters only, in groups of three (`"482913"` ->
/// `["482", "913"]`). Empty when there is nothing to show.
pub fn sas_groups(sas: &str) -> Vec<String> {
    let chars: Vec<char> = sas.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    chars.chunks(3).map(|c| c.iter().collect()).collect()
}

/// The SAS as a screen reader should say it: one character at a time.
pub fn sas_spoken(sas: &str) -> String {
    let chars: Vec<String> = sas_groups(sas).concat().chars().map(String::from).collect();
    format!("Verification code {}", chars.join(" "))
}

fn texture_for(uri: &str) -> Option<gdk::MemoryTexture> {
    let (px, side) = qr_rgb(uri, 8)?;
    let side_i = i32::try_from(side).ok()?;
    Some(gdk::MemoryTexture::new(
        side_i,
        side_i,
        gdk::MemoryFormat::R8g8b8,
        &glib::Bytes::from_owned(px),
        side * 3,
    ))
}

// ---------------------------------------------------------------------------------------------
// Small local pieces: text, the step rail, the dialog frame
// ---------------------------------------------------------------------------------------------

fn text(s: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// A glass pill whose label can change after it is built ("Copy code" -> "Copied").
fn glass_pill(symbol: &str, label: &str) -> (gtk::Button, gtk::Label) {
    let b = gtk::Button::new();
    b.add_css_class("cg-action");
    b.add_css_class("cg-glassy");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.set_halign(gtk::Align::Center);
    row.append(&icon(symbol, 18, false));
    let l = gtk::Label::new(Some(label));
    row.append(&l);
    b.set_child(Some(&row));
    set_accessible_label(&b, label, false);
    (b, l)
}

/// Where the flow is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Scan = 0,
    Compare = 1,
    Connected = 2,
}

const STEP_TITLES: [&str; 3] = ["Scan", "Compare", "Connected"];

/// Three numbered dots joined by hairlines: done steps turn into accent checks, the current
/// one is a solid accent dot, a failed one an error dot.
struct StepRail {
    root: gtk::Box,
    dots: Vec<(gtk::Box, gtk::Label, gtk::Widget, gtk::Label)>,
    lines: Vec<gtk::Box>,
}

impl StepRail {
    fn new() -> StepRail {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, space::XS);
        root.add_css_class("cg-pair-rail");
        root.set_accessible_role(gtk::AccessibleRole::Group);
        let mut dots = Vec::new();
        let mut lines = Vec::new();
        for (i, title) in STEP_TITLES.iter().enumerate() {
            if i > 0 {
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                line.add_css_class("cg-pair-line");
                line.set_size_request(12, 2);
                line.set_valign(gtk::Align::Center);
                line.set_hexpand(true);
                root.append(&line);
                lines.push(line);
            }
            let item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("cg-pair-dot");
            let side = if mac::enabled() { 22 } else { 26 };
            dot.set_size_request(side, side);
            dot.set_valign(gtk::Align::Center);
            let num = gtk::Label::new(Some(&(i + 1).to_string()));
            num.add_css_class("cg-pair-dot-num");
            num.set_xalign(0.5);
            num.set_size_request(side, side);
            let check = glyph::plain(crate::design::icon::sym::CHECK, if mac::enabled() { 14 } else { 16 }, true);
            let side = if mac::enabled() { 22 } else { 26 };
            check.set_size_request(side, side);
            check.set_visible(false);
            dot.append(&num);
            dot.append(&check);
            let label = gtk::Label::new(Some(title));
            label.add_css_class("cg-pair-step");
            item.append(&dot);
            item.append(&label);
            root.append(&item);
            dots.push((dot, num, check, label));
        }
        let rail = StepRail { root, dots, lines };
        rail.set(Step::Scan, false);
        rail
    }

    fn set(&self, current: Step, failed: bool) {
        let cur = current as usize;
        for (i, (dot, num, check, label)) in self.dots.iter().enumerate() {
            for c in ["cg-current", "cg-done", "cg-failed"] {
                dot.remove_css_class(c);
                label.remove_css_class(c);
            }
            let state = if i < cur || (i == cur && current == Step::Connected && !failed) {
                "cg-done"
            } else if i == cur {
                if failed {
                    "cg-failed"
                } else {
                    "cg-current"
                }
            } else {
                ""
            };
            if !state.is_empty() {
                dot.add_css_class(state);
                label.add_css_class(state);
            }
            let done = state == "cg-done";
            num.set_visible(!done);
            check.set_visible(done);
        }
        for (i, line) in self.lines.iter().enumerate() {
            if i < cur {
                line.add_css_class("cg-done");
            } else {
                line.remove_css_class("cg-done");
            }
        }
        let what = if failed { "needs attention" } else { "current" };
        set_accessible_label(
            &self.root,
            &format!("Step {} of 3, {}: {}", cur + 1, STEP_TITLES[cur], what),
            false,
        );
    }
}

/// The dialog frame shared by both flows: an ambient backdrop, a flat header bar with only the
/// close button, and a scrolling body with the Lens page margins.
fn dialog_frame(title: &str, width: i32) -> (adw::Dialog, gtk::Box) {
    install_css();
    let dialog = adw::Dialog::new();
    dialog.set_title(title);
    dialog.set_content_width(width);
    // Breakpoints need a minimum size; below it the dialog scrolls.
    dialog.set_width_request(340);
    dialog.set_height_request(420);
    dialog.add_css_class("cg-pair-dialog");
    let toolbar = adw::ToolbarView::new();
    toolbar.set_top_bar_style(adw::ToolbarStyle::Flat);
    let header = adw::HeaderBar::new();
    header.set_show_title(false);
    toolbar.add_top_bar(&header);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_top(space::XS);
    body.set_margin_bottom(space::XL + space::XS);
    body.set_margin_start(space::XXL);
    body.set_margin_end(space::XXL);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_propagate_natural_height(true);
    scroll.set_child(Some(&body));
    toolbar.set_content(Some(&scroll));
    dialog.set_child(Some(&AmbientLayer::wrap(&toolbar)));
    (dialog, body)
}

// ---------------------------------------------------------------------------------------------
// QR dialog
// ---------------------------------------------------------------------------------------------

/// Opens the QR pairing dialog: it adds a phone, the ones already paired stay.
pub fn present_qr(ctx: &Ctx) {
    present_qr_for(ctx, None);
}

/// Pairs the phone of `peer` again. When the phone that scans the code turns out to be the same
/// one, the new pairing takes the old one's place.
pub fn present_again(ctx: &Ctx, peer: &str) {
    present_qr_for(ctx, Some(peer.to_owned()));
}

fn present_qr_for(ctx: &Ctx, again: Option<String>) {
    let open = OPEN_FLOW.with(|f| f.borrow().is_some());
    if !open && ctx.state.with(|d| d.pairing == PairingActivity::Idle) {
        open_qr(ctx, again);
    }
}

/// Why the QR flow stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Problem {
    /// No private interface to listen on.
    NoNetwork,
    /// The two-minute code ran out.
    Expired,
    /// The listener, the handshake or the key store failed.
    Failed,
}

impl Problem {
    fn symbol(self) -> &'static str {
        match self {
            Problem::NoNetwork => crate::design::icon::sym::WIFI_OFF,
            Problem::Expired => "timer_off",
            Problem::Failed => crate::design::icon::sym::LINK_OFF,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Problem::NoNetwork => "No network to pair on",
            Problem::Expired => "That code expired",
            Problem::Failed => "Pairing didn’t finish",
        }
    }
}

const QR_LEAD: &str =
    "On the phone, open Conduit and tap Pair, then scan this code. Both devices must be on this network.";
const EXPIRED_TEXT: &str = "Codes last two minutes, so a photo of this screen can’t be used later. Make a new one when the phone is ready.";

/// Guidance when `fw` blocks inbound connections: the phone's pairing connection never arrives.
fn firewall_text(fw: Firewall) -> String {
    format!(
        "{} is on and blocks incoming connections, so the phone can’t reach this computer. Run once in a terminal:\n{}",
        fw.name(),
        fw.allow_command(PREFERRED_PAIRING_PORT)
    )
}

struct QrView {
    dialog: adw::Dialog,
    rail: StepRail,
    title: gtk::Label,
    lead: gtk::Label,
    /// Network chooser row (hidden once paired).
    network_row: gtk::Box,
    ifaces: gtk::DropDown,
    /// Shown when a host firewall (ufw / firewalld) blocks inbound connections by default: the
    /// phone's connection to the pairing port would be dropped silently.
    firewall_note: gtk::Label,
    /// Listening actions: copy the code, pair over USB instead.
    listen_actions: gtk::Box,
    copy: gtk::Button,
    copy_label: gtk::Label,
    usb_link: gtk::Button,
    /// Problem actions: try again (`qr.retry`), pair over USB instead.
    problem_actions: gtk::Box,
    usb_alt: gtk::Button,
    /// Paired: connection status and Done.
    done_actions: gtk::Box,
    done_dot: gtk::Box,
    done_status: gtk::Label,
    /// "Is this the same phone as …?", when that can't be told.
    same_box: gtk::Box,
    same_question: gtk::Label,
    same_yes: gtk::Button,
    same_no: gtk::Button,
    footnote: gtk::Box,
    // The hero slab.
    slab: Option<GlassSurface>,
    stack: gtk::Stack,
    picture: gtk::Picture,
    countdown: gtk::Label,
    /// The success mark; the new look has it still.
    orb: Option<GlassSurface>,
    bead: gtk::Box,
    orb_glyph: gtk::Widget,
    /// The running success spring (held so it plays to the end).
    orb_anim: RefCell<Option<adw::SpringAnimation>>,
    sas: gtk::Box,
    problem_orb_glyph: gtk::Widget,
    problem_caption: gtk::Label,
}

struct QrFlow {
    ctx: Ctx,
    view: QrView,
    generation: Cell<u64>,
    cancelled: Cell<bool>,
    session: RefCell<Option<Arc<PairingSessionHandle>>>,
    /// The pairing URI while the code is shown (wiped on replace and when the dialog closes).
    uri: RefCell<Option<Zeroizing<String>>>,
    interfaces: RefCell<Vec<LocalInterfaceEndpoint>>,
    host_name: RefCell<String>,
    awaiting_connect: Cell<bool>,
    listener: Cell<Option<crate::state::ListenerId>>,
    /// Set while the dropdown is filled programmatically.
    filling: Cell<bool>,
    /// The entry this pairing was started from ("Pair again").
    again: Option<String>,
}

fn open_qr(ctx: &Ctx, again: Option<String>) {
    let view = build_qr_view();
    let flow = Rc::new(QrFlow {
        ctx: ctx.clone(),
        view,
        generation: Cell::new(0),
        cancelled: Cell::new(false),
        session: RefCell::new(None),
        uri: RefCell::new(None),
        interfaces: RefCell::new(Vec::new()),
        host_name: RefCell::new(String::new()),
        awaiting_connect: Cell::new(false),
        listener: Cell::new(None),
        filling: Cell::new(false),
        again,
    });
    OPEN_FLOW.with(|f| *f.borrow_mut() = Some(Rc::clone(&flow)));
    {
        let weak = Rc::downgrade(&flow);
        ctx.hub.spawn(firewall::detect(), move |fw| {
            if let Some(f) = weak.upgrade() {
                f.view.set_firewall(fw);
            }
        });
    }

    // Signal handlers hold the flow weakly: the flow owns the dialog, so a strong reference
    // here would keep both alive forever.
    {
        let weak = Rc::downgrade(&flow);
        flow.view.dialog.connect_closed(move |_| {
            if let Some(f) = weak.upgrade() {
                f.close();
            }
        });
    }
    {
        let weak = Rc::downgrade(&flow);
        flow.view.copy.connect_clicked(move |b| {
            let Some(f) = weak.upgrade() else { return };
            let uri = f.uri.borrow().clone();
            if let Some(uri) = uri {
                crate::toasts::copy_text(&uri);
                f.view.copy_label.set_text("Copied");
                set_accessible_label(b, "Copied", false);
            }
        });
    }
    // "Pair over USB instead": close this flow, then open the code dialog.
    for b in [&flow.view.usb_link, &flow.view.usb_alt] {
        let weak = Rc::downgrade(&flow);
        b.connect_clicked(move |_| {
            let Some(f) = weak.upgrade() else { return };
            f.view.dialog.close();
            f.close();
            present_code(&f.ctx);
        });
    }
    {
        let weak = Rc::downgrade(&flow);
        flow.view.ifaces.connect_selected_notify(move |dd| {
            let Some(f) = weak.upgrade() else { return };
            if f.filling.get() {
                return;
            }
            let iface = f.interfaces.borrow().get(dd.selected() as usize).cloned();
            if let Some(i) = iface {
                f.start_on(i);
            }
        });
    }
    // Post-pairing connection progress, like the macOS panel's status row.
    {
        let weak = Rc::downgrade(&flow);
        let id = ctx.state.listen(move |d, ch| {
            let Some(f) = weak.upgrade() else { return };
            if !f.awaiting_connect.get() || !ch.contains(Changes::SESSION | Changes::LATENCY) {
                return;
            }
            if d.session.state == ConnState::Active {
                let badge = route_badge(d.session.state, &d.session.route, d.latency_ms).unwrap_or_default();
                f.view.set_connection(&format!("Connected · {badge}"), true);
                f.awaiting_connect.set(false);
            } else if let Some(p) = d.problem_text() {
                f.view.set_connection(&p, false);
            } else {
                f.view.set_connection("Connecting…", false);
            }
        });
        flow.listener.set(Some(id));
    }

    flow.view.dialog.present(ctx.window().as_ref());
    flow.load_interfaces();
}

/// The hero slab's parts.
struct Hero {
    slab: GlassSurface,
    ghost: gtk::Box,
    stack: gtk::Stack,
    picture: gtk::Picture,
    countdown: gtk::Label,
    orb: GlassSurface,
    bead: gtk::Box,
    orb_glyph: gtk::Widget,
    sas: gtk::Box,
    problem_orb_glyph: gtk::Widget,
    problem_caption: gtk::Label,
}

/// The hero glass tile and its pages (`loading`, `qr`, `sas`, `problem`).
fn build_hero() -> Hero {
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.set_transition_duration(motion::PAGE_FADE_MS);
    stack.set_vhomogeneous(true);
    stack.set_hhomogeneous(true);

    // A plain glass tile: this computer shows the code, so nothing here suggests a phone.
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);

    // loading: the card's footprint with a spinner, so nothing jumps when the code lands.
    let loading = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let ghost = gtk::Box::new(gtk::Orientation::Vertical, 0);
    ghost.add_css_class("cg-pair-wait");
    ghost.set_size_request(QR_SIDE + 2 * CARD_PAD, QR_SIDE + 2 * CARD_PAD);
    ghost.set_halign(gtk::Align::Center);
    let spinner = gtk::Spinner::new();
    spinner.set_spinning(true);
    spinner.set_size_request(32, 32);
    spinner.set_vexpand(true);
    spinner.set_valign(gtk::Align::Center);
    ghost.append(&spinner);
    loading.append(&ghost);
    let prep = text("Preparing a one-time code…", &["cg-label", "cg-ink-muted"]);
    prep.set_xalign(0.5);
    prep.set_justify(gtk::Justification::Center);
    prep.set_margin_top(space::L + space::XS);
    loading.append(&prep);
    stack.add_named(&loading, Some("loading"));

    // qr: the white card, then the countdown.
    let qr = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("cg-pair-card");
    card.set_halign(gtk::Align::Center);
    let picture = gtk::Picture::new();
    picture.set_size_request(QR_SIDE, QR_SIDE);
    picture.set_can_shrink(true);
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_halign(gtk::Align::Center);
    picture.add_css_class("conduit-qr");
    picture.set_alternative_text(Some("Pairing QR code"));
    card.append(&picture);
    qr.append(&card);
    let timer = gtk::Box::new(gtk::Orientation::Horizontal, space::XS);
    timer.set_halign(gtk::Align::Center);
    timer.set_margin_top(space::L);
    let countdown = gtk::Label::new(Some(&countdown_text(QR_TTL_SECS)));
    // Sans with tabular figures (not the code face), no tracking around the colon.
    countdown.add_css_class("cg-pair-timer");
    countdown.add_css_class("cg-ink-strong");
    countdown.set_valign(gtk::Align::Baseline);
    let left = gtk::Label::new(Some("left on this code"));
    left.add_css_class("cg-label");
    left.add_css_class("cg-ink-muted");
    left.set_valign(gtk::Align::Baseline);
    timer.append(&countdown);
    timer.append(&left);
    qr.append(&timer);
    stack.add_named(&qr, Some("qr"));

    // sas: the check orb springs in over the verification digits.
    let sas_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sas_page.set_valign(gtk::Align::Center);
    // A solid accent bead seen through a clear glass orb.
    let orb_glyph = icon(crate::design::icon::sym::CHECK, 36, true);
    let bead = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bead.add_css_class("cg-pair-bead");
    bead.set_size_request(BEAD, BEAD);
    bead.append(&orb_glyph);
    crate::design::widgets::lens::centre_in_tile(&bead, &orb_glyph);
    bead.set_halign(gtk::Align::Center);
    bead.set_valign(gtk::Align::Center);
    let orb = GlassSurface::with_child(&bead);
    orb.set_variant(GlassVariant::Clear);
    orb.set_radius(shape::FULL);
    orb.set_size_request(ORB, ORB);
    orb.set_halign(gtk::Align::Center);
    orb.set_valign(gtk::Align::Center);
    // A fixed-height well so the orb's spring never moves the digits.
    let well = gtk::Box::new(gtk::Orientation::Vertical, 0);
    well.set_size_request(-1, 112);
    well.set_valign(gtk::Align::Center);
    orb.set_vexpand(true);
    well.append(&orb);
    sas_page.append(&well);
    let sas_caption = text("Verification code", &["cg-label", "cg-ink-muted"]);
    sas_caption.set_xalign(0.5);
    sas_caption.set_margin_top(space::L);
    sas_page.append(&sas_caption);
    let sas = gtk::Box::new(gtk::Orientation::Horizontal, space::S);
    sas.add_css_class("cg-pair-sas");
    sas.set_halign(gtk::Align::Center);
    sas.set_margin_top(space::S);
    sas.set_accessible_role(gtk::AccessibleRole::Img);
    sas_page.append(&sas);
    let sas_note = text("Match these on your phone", &["cg-caption", "cg-ink-faint"]);
    sas_note.set_xalign(0.5);
    sas_note.set_justify(gtk::Justification::Center);
    sas_note.set_margin_top(space::M);
    sas_page.append(&sas_note);
    stack.add_named(&sas_page, Some("sas"));

    // problem: an honest orb where the code was.
    let problem = gtk::Box::new(gtk::Orientation::Vertical, 0);
    problem.set_valign(gtk::Align::Center);
    let problem_orb_glyph = icon(Problem::Failed.symbol(), 36, false);
    problem_orb_glyph.set_halign(gtk::Align::Center);
    problem_orb_glyph.set_valign(gtk::Align::Center);
    problem_orb_glyph.add_css_class("cg-ink-body");
    let porb = GlassSurface::with_child(&problem_orb_glyph);
    porb.set_radius(shape::FULL);
    porb.set_size_request(88, 88);
    porb.set_halign(gtk::Align::Center);
    problem.append(&porb);
    let problem_caption = text("", &["cg-label", "cg-ink-muted"]);
    problem_caption.set_xalign(0.5);
    problem_caption.set_justify(gtk::Justification::Center);
    problem_caption.set_margin_top(space::M);
    problem.append(&problem_caption);
    stack.add_named(&problem, Some("problem"));

    column.append(&stack);
    let slab = GlassSurface::with_child(&column);
    slab.set_radius(TILE_RADIUS);
    slab.set_padding(SLAB_PAD, SLAB_PAD, space::XL, SLAB_PAD);
    slab.set_elevation(3);
    slab.set_variant(GlassVariant::Clear);
    slab.set_valign(gtk::Align::Center);
    slab.set_halign(gtk::Align::Center);
    Hero { slab, ghost, stack, picture, countdown, orb, bead, orb_glyph, sas, problem_orb_glyph, problem_caption }
}

fn build_qr_view() -> QrView {
    let (view, breakpoints) = build_qr_parts();
    for bp in breakpoints {
        view.dialog.add_breakpoint(bp);
    }
    view
}

/// The QR view with its layout breakpoints not yet attached (the dialog takes them; the
/// snapshot test hosts the content in its own breakpoint bin).
fn build_qr_parts() -> (QrView, Vec<adw::Breakpoint>) {
    if mac::enabled() {
        return sheet::qr();
    }
    let (dialog, body) = dialog_frame("Pair via QR", 880);

    let split = gtk::Box::new(gtk::Orientation::Horizontal, space::XXL + space::S);
    body.append(&split);

    // Left: rail, headline, lead, network, actions, footnote.
    let copy_col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    copy_col.set_hexpand(true);
    copy_col.set_valign(gtk::Align::Center);
    copy_col.set_size_request(240, -1);
    let rail = StepRail::new();
    copy_col.append(&rail.root);
    let title = text("Pair your phone", &["cg-display", "cg-ink-strong"]);
    title.set_margin_top(space::L + space::XS);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    copy_col.append(&title);
    let lead = text(QR_LEAD, &["cg-body-large", "cg-ink-body"]);
    lead.set_margin_top(space::S + 2);
    lead.set_max_width_chars(40);
    copy_col.append(&lead);

    let network_row = gtk::Box::new(gtk::Orientation::Horizontal, space::S);
    network_row.set_margin_top(space::L);
    let net_icon = icon(crate::design::icon::sym::WIFI, 20, false);
    net_icon.add_css_class("cg-ink-muted");
    network_row.append(&net_icon);
    let net_label = text("Network", &["cg-label", "cg-ink-muted"]);
    net_label.set_wrap(false);
    network_row.append(&net_label);
    let ifaces = gtk::DropDown::from_strings(&[]);
    ifaces.set_tooltip_text(Some("Network the phone must be on"));
    ifaces.update_property(&[gtk::accessible::Property::Label("Network the phone must be on")]);
    ifaces.add_css_class("cg-pair-network");
    ifaces.set_hexpand(true);
    ifaces.set_halign(gtk::Align::Start);
    network_row.append(&ifaces);
    copy_col.append(&network_row);

    let firewall_note = text("", &["cg-label", "cg-ink-muted"]);
    firewall_note.set_margin_top(space::S);
    firewall_note.set_max_width_chars(44);
    firewall_note.set_selectable(true);
    firewall_note.set_visible(false);
    copy_col.append(&firewall_note);

    // Listening actions.
    let listen_actions = gtk::Box::new(gtk::Orientation::Horizontal, space::S);
    listen_actions.set_margin_top(space::L + space::XS);
    let (copy, copy_label) = glass_pill(crate::design::icon::sym::COPY, "Copy code");
    copy.set_sensitive(false);
    listen_actions.append(&copy);
    let usb_link = link_button("Pair over USB instead");
    usb_link.set_valign(gtk::Align::Center);
    listen_actions.append(&usb_link);
    copy_col.append(&listen_actions);

    // Problem actions.
    let problem_actions = gtk::Box::new(gtk::Orientation::Horizontal, space::S);
    problem_actions.set_margin_top(space::L + space::XS);
    let retry = action_pill(Some("refresh"), "Try Again", PillKind::Primary);
    // Activates `qr.retry` (installed once the interfaces are known). Not an action-name
    // binding: the button must look ready whenever it is shown.
    retry.connect_clicked(|b| {
        let _ = b.activate_action("qr.retry", None);
    });
    problem_actions.append(&retry);
    let (usb_alt, _) = glass_pill(crate::design::icon::sym::USB, "Pair over USB");
    problem_actions.append(&usb_alt);
    problem_actions.set_visible(false);
    copy_col.append(&problem_actions);

    // Paired: status line and Done.
    let done_actions = gtk::Box::new(gtk::Orientation::Vertical, space::L);
    done_actions.set_margin_top(space::L);
    let status_row = gtk::Box::new(gtk::Orientation::Horizontal, space::S - 2);
    status_row.add_css_class("cg-status-pill");
    status_row.set_halign(gtk::Align::Start);
    let done_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    done_dot.add_css_class("cg-dot");
    done_dot.add_css_class("cg-connecting");
    done_dot.set_valign(gtk::Align::Center);
    let done_status = gtk::Label::new(Some("Connecting…"));
    done_status.add_css_class("cg-label");
    done_status.set_wrap(true);
    done_status.set_xalign(0.0);
    status_row.append(&done_dot);
    status_row.append(&done_status);
    done_actions.append(&status_row);
    let same_box = gtk::Box::new(gtk::Orientation::Vertical, space::S);
    let same_question = text("", &["cg-label", "cg-ink-strong"]);
    same_question.set_max_width_chars(40);
    same_box.append(&same_question);
    let same_body = text(SAME_PHONE_BODY, &["cg-caption", "cg-ink-muted"]);
    same_body.set_max_width_chars(44);
    same_box.append(&same_body);
    let same_row = gtk::Box::new(gtk::Orientation::Horizontal, space::S);
    same_row.set_margin_top(space::XS);
    let same_yes = action_pill(None, "Same phone", PillKind::Glass);
    let same_no = action_pill(None, "Another phone", PillKind::Glass);
    same_row.append(&same_yes);
    same_row.append(&same_no);
    same_box.append(&same_row);
    same_box.set_visible(false);
    done_actions.append(&same_box);
    let done = action_pill(None, "Done", PillKind::Primary);
    done.set_halign(gtk::Align::Start);
    done.set_size_request(140, -1);
    {
        let d = dialog.downgrade();
        done.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    }
    done_actions.append(&done);
    done_actions.set_visible(false);
    copy_col.append(&done_actions);

    let footnote = gtk::Box::new(gtk::Orientation::Horizontal, space::XS);
    footnote.set_margin_top(space::XL);
    let shield = icon(crate::design::icon::sym::SHIELD, 16, false);
    shield.add_css_class("cg-ink-faint");
    shield.set_valign(gtk::Align::Start);
    footnote.append(&shield);
    let fine = text(
        "The code works once. Keys are made on this computer and your phone and never leave them.",
        &["cg-caption", "cg-ink-faint"],
    );
    fine.set_max_width_chars(44);
    footnote.append(&fine);
    copy_col.append(&footnote);

    split.append(&copy_col);

    let Hero { slab, ghost, stack, picture, countdown, orb, bead, orb_glyph, sas, problem_orb_glyph, problem_caption } =
        build_hero();
    split.append(&slab);

    // Compact: a smaller hero and headline. Stacked: one column, the hero first.
    let compact = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        COMPACT_SP,
        adw::LengthUnit::Sp,
    ));
    compact.add_setter(&picture, "width-request", Some(&QR_SIDE_COMPACT.to_value()));
    compact.add_setter(&picture, "height-request", Some(&QR_SIDE_COMPACT.to_value()));
    compact.add_setter(&ghost, "width-request", Some(&(QR_SIDE_COMPACT + 2 * CARD_PAD).to_value()));
    compact.add_setter(&ghost, "height-request", Some(&(QR_SIDE_COMPACT + 2 * CARD_PAD).to_value()));
    compact.add_setter(&split, "spacing", Some(&(space::L + space::XXS).to_value()));
    compact.add_setter(&body, "margin-start", Some(&(space::L + space::XXS).to_value()));
    compact.add_setter(&body, "margin-end", Some(&(space::L + space::XXS).to_value()));
    compact.add_setter(
        &title,
        "css-classes",
        Some(&vec!["cg-headline".to_owned(), "cg-ink-strong".to_owned()].to_value()),
    );
    let stacked = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        STACKED_SP,
        adw::LengthUnit::Sp,
    ));
    stacked.add_setter(&picture, "width-request", Some(&QR_SIDE_COMPACT.to_value()));
    stacked.add_setter(&picture, "height-request", Some(&QR_SIDE_COMPACT.to_value()));
    stacked.add_setter(&ghost, "width-request", Some(&(QR_SIDE_COMPACT + 2 * CARD_PAD).to_value()));
    stacked.add_setter(&ghost, "height-request", Some(&(QR_SIDE_COMPACT + 2 * CARD_PAD).to_value()));
    stacked.add_setter(&split, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
    stacked.add_setter(&split, "spacing", Some(&space::L.to_value()));
    stacked.add_setter(&body, "margin-start", Some(&(space::L).to_value()));
    stacked.add_setter(&body, "margin-end", Some(&(space::L).to_value()));
    stacked.add_setter(
        &title,
        "css-classes",
        Some(&vec!["cg-headline".to_owned(), "cg-ink-strong".to_owned()].to_value()),
    );
    // Wide: larger verification digits (compact sizes are the default so the first,
    // pre-breakpoint layout never needs more width than a narrow dialog has).
    let wide = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MinWidth,
        COMPACT_SP + 1.0,
        adw::LengthUnit::Sp,
    ));
    wide.add_setter(&sas, "css-classes", Some(&vec!["cg-pair-sas".to_owned(), "cg-large".to_owned()].to_value()));
    let breakpoints = vec![compact, stacked, wide];

    (
        QrView {
            dialog,
            rail,
            title,
            lead,
            network_row,
            ifaces,
            firewall_note,
            listen_actions,
            copy,
            copy_label,
            usb_link,
            problem_actions,
            usb_alt,
            done_actions,
            done_dot,
            done_status,
            same_box,
            same_question,
            same_yes,
            same_no,
            footnote,
            slab: Some(slab),
            stack,
            picture,
            countdown,
            orb: Some(orb),
            bead,
            orb_glyph,
            orb_anim: RefCell::new(None),
            sas,
            problem_orb_glyph,
            problem_caption,
        },
        breakpoints,
    )
}

impl QrView {
    fn show_actions(&self, which: &str) {
        self.listen_actions.set_visible(which == "listen");
        self.problem_actions.set_visible(which == "problem");
        self.done_actions.set_visible(which == "done");
        self.network_row.set_visible(which != "done");
        self.footnote.set_visible(which != "done");
        self.firewall_note.set_visible(which != "done" && !self.firewall_note.text().is_empty());
    }

    /// Names the blocking firewall and the one command that opens the pairing port.
    fn set_firewall(&self, fw: Option<Firewall>) {
        let msg = fw.map(firewall_text).unwrap_or_default();
        self.firewall_note.set_text(&msg);
        self.firewall_note.set_visible(!msg.is_empty() && self.network_row.is_visible());
    }

    /// A new code is being made.
    fn show_loading(&self) {
        self.rail.set(Step::Scan, false);
        self.title.set_text("Pair your phone");
        self.lead.set_text(QR_LEAD);
        self.copy.set_sensitive(false);
        self.show_actions("listen");
        self.stack.set_visible_child_name("loading");
    }

    /// The code is up and the phone may scan it.
    fn show_code(&self, texture: &gdk::MemoryTexture) {
        self.picture.set_paintable(Some(texture));
        self.rail.set(Step::Scan, false);
        self.title.set_text("Pair your phone");
        self.lead.set_text(QR_LEAD);
        self.copy_label.set_text("Copy code");
        set_accessible_label(&self.copy, "Copy code", false);
        self.copy.set_sensitive(true);
        self.show_actions("listen");
        self.stack.set_visible_child_name("qr");
    }

    fn set_countdown(&self, secs: u32) {
        self.countdown.set_text(&countdown_text(secs));
        self.countdown
            .update_property(&[gtk::accessible::Property::Label(&format!("Code expires in {}", countdown_text(secs)))]);
    }

    /// Paired: the SAS on the hero, the orb springs in.
    fn show_paired(&self, name: &str, sas: &str) {
        self.rail.set(Step::Compare, false);
        self.title.set_text(&format!("Paired with {name}"));
        self.lead.set_text("Check the phone shows the same code. If it differs, unpair it and pair again.");
        self.ifaces.set_sensitive(false);
        self.set_connection("Connecting…", false);
        self.show_actions("done");

        while let Some(c) = self.sas.first_child() {
            self.sas.remove(&c);
        }
        let groups = sas_groups(sas);
        for (gi, group) in groups.iter().enumerate() {
            let g = gtk::Box::new(gtk::Orientation::Horizontal, space::XXS);
            for ch in group.chars() {
                let d = gtk::Label::new(Some(&ch.to_string()));
                d.add_css_class("cg-pair-digit");
                d.set_xalign(0.5);
                g.append(&d);
            }
            if gi > 0 {
                g.set_margin_start(space::XXS);
            }
            self.sas.append(&g);
        }
        set_accessible_label(&self.sas, &sas_spoken(sas), false);
        self.stack.set_visible_child_name("sas");
        self.pop_orb();
        let mut i = 0;
        let mut child = self.sas.first_child();
        while let Some(c) = child {
            motion::enter(&c, motion::stagger_delay(i + 3));
            i += 1;
            child = c.next_sibling();
        }
    }

    /// The success spring: the orb grows from a bead with a little overshoot and its check
    /// fills in; the slab's corners breathe with it.
    fn pop_orb(&self) {
        const FROM: f64 = 20.0;
        let side = f64::from(ORB);
        let Some(orb_w) = &self.orb else { return };
        let bead_of = move |v: f64| (v * f64::from(BEAD) / side).max(1.0).round() as i32;
        if let Some(a) = self.orb_anim.take() {
            a.skip();
        }
        if !motion::enabled(orb_w) {
            orb_w.set_size_request(ORB, ORB);
            self.bead.set_size_request(BEAD, BEAD);
            icon::set_fill(&self.orb_glyph, 1.0);
            return;
        }
        let orb = orb_w.downgrade();
        let bead = self.bead.downgrade();
        let glyph = self.orb_glyph.downgrade();
        orb_w.set_size_request(FROM as i32, FROM as i32);
        self.bead.set_size_request(bead_of(FROM), bead_of(FROM));
        let anim = motion::spring(orb_w, FROM, side, motion::FAST_SPATIAL, move |v| {
            let s = v.max(1.0).round() as i32;
            if let Some(o) = orb.upgrade() {
                o.set_size_request(s, s);
            }
            if let Some(b) = bead.upgrade() {
                b.set_size_request(bead_of(v), bead_of(v));
            }
            if let Some(g) = glyph.upgrade() {
                icon::set_fill(&g, ((v - FROM) / (side - FROM)).clamp(0.0, 1.0));
            }
        });
        self.orb_anim.replace(Some(anim));
        // The slab's corners tighten and spring back with the orb (Liquid morph).
        let Some(slab) = &self.slab else { return };
        slab.set_radius(TILE_RADIUS - 10.0);
        let slab = slab.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(160), move || {
            if let Some(s) = slab.upgrade() {
                s.set_radius(TILE_RADIUS);
            }
        });
    }

    /// Asks whether the phone just paired is `name`, which is in the list already.
    fn ask_same(&self, name: &str) {
        self.same_question.set_text(&same_phone_question(name));
        self.same_box.set_visible(true);
    }

    fn set_connection(&self, text: &str, connected: bool) {
        self.done_status.set_text(text);
        for (c, on) in [("live", connected), ("busy", !connected)] {
            if on {
                self.done_dot.add_css_class(c);
            } else {
                self.done_dot.remove_css_class(c);
            }
        }
        if connected {
            self.done_dot.remove_css_class("cg-connecting");
            self.done_dot.add_css_class("cg-route-usb");
            self.rail.set(Step::Connected, false);
        } else {
            self.done_dot.remove_css_class("cg-route-usb");
            self.done_dot.add_css_class("cg-connecting");
        }
    }

    fn show_problem(&self, problem: Problem, msg: &str) {
        self.rail.set(Step::Scan, true);
        self.title.set_text(problem.title());
        self.lead.set_text(msg);
        glyph::set(&self.problem_orb_glyph, problem.symbol());
        self.problem_caption.set_text(match problem {
            Problem::NoNetwork => "No code without a network",
            Problem::Expired => "This code can’t be scanned now",
            Problem::Failed => "No code on screen",
        });
        self.copy.set_sensitive(false);
        self.show_actions("problem");
        // With no interface there is nothing to choose between.
        self.network_row.set_visible(problem != Problem::NoNetwork);
        self.stack.set_visible_child_name("problem");
    }
}

impl QrFlow {
    fn load_interfaces(self: &Rc<Self>) {
        let f = Rc::clone(self);
        // Interface enumeration and the hostname read are I/O: off the main thread.
        self.ctx.hub.spawn_blocking(
            || (pairing_interfaces(), host_name()),
            move |(list, name): (Vec<LocalInterfaceEndpoint>, String)| {
                *f.host_name.borrow_mut() = name;
                f.filling.set(true);
                let labels: Vec<String> = list.iter().map(LocalInterfaceEndpoint::badge).collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                f.view.ifaces.set_model(Some(&gtk::StringList::new(&refs)));
                f.view.ifaces.set_sensitive(list.len() > 1);
                f.filling.set(false);
                let first = list.first().cloned();
                *f.interfaces.borrow_mut() = list;
                match first {
                    Some(i) => f.start_on(i),
                    None => f.show_error(
                        Problem::NoNetwork,
                        "Connect this computer to Wi-Fi, Ethernet or the phone's hotspot / USB tethering, \
                         or use Pair via Code over USB.",
                    ),
                }
                f.install_retry();
            },
        );
    }

    fn install_retry(self: &Rc<Self>) {
        let group = gtk::gio::SimpleActionGroup::new();
        let retry = gtk::gio::SimpleAction::new("retry", None);
        let weak = Rc::downgrade(self);
        retry.connect_activate(move |_, _| {
            if let Some(f) = weak.upgrade() {
                let idx = f.view.ifaces.selected() as usize;
                let iface = f.interfaces.borrow().get(idx).cloned().or_else(|| f.interfaces.borrow().first().cloned());
                match iface {
                    Some(i) => f.start_on(i),
                    None => f.load_interfaces(),
                }
            }
        });
        group.add_action(&retry);
        self.view.dialog.insert_action_group("qr", Some(&group));
    }

    fn bump(&self) -> u64 {
        let g = self.generation.get().wrapping_add(1);
        self.generation.set(g);
        if let Some(s) = self.session.borrow_mut().take() {
            s.cancel();
        }
        g
    }

    fn start_on(self: &Rc<Self>, iface: LocalInterfaceEndpoint) {
        let gen = self.bump();
        self.cancelled.set(false);
        *self.uri.borrow_mut() = None;
        self.view.show_loading();
        self.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Pairing);
        let f = Rc::clone(self);
        let bind = iface.ip.to_string();
        let name = self.host_name.borrow().clone();
        self.ctx.hub.spawn(
            async move { start_pairing_session_on_port(bind, name, PREFERRED_PAIRING_PORT).await },
            move |r| {
            if f.generation.get() != gen || f.cancelled.get() {
                if let Ok(h) = r {
                    h.cancel();
                }
                return;
            }
            match r {
                Ok(handle) => f.listening(gen, handle),
                Err(e) => {
                    f.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
                    f.show_error(
                        Problem::Failed,
                        &format!("Couldn't start pairing on this network: {}", error_text(&e)),
                    );
                }
            }
        });
    }

    fn listening(self: &Rc<Self>, gen: u64, handle: Arc<PairingSessionHandle>) {
        let uri = Zeroizing::new(handle.uri());
        let Some(texture) = texture_for(&uri) else {
            handle.cancel();
            self.show_error(Problem::Failed, "Couldn't draw the QR code. Use Copy code or Pair via Code instead.");
            return;
        };
        *self.uri.borrow_mut() = Some(uri);
        *self.session.borrow_mut() = Some(Arc::clone(&handle));
        self.view.show_code(&texture);
        self.run_countdown(gen);

        let f = Rc::clone(self);
        self.ctx.hub.spawn(
            async move {
                let res = handle.await_result().await?;
                // Into a wiping buffer at once; the plain record is consumed here.
                let conduit_ffi::LanPairingResult { session_key, peer_id, device_name, sas_code, remote_host } = res;
                let dev = PairedDevice {
                    secret: Zeroizing::new(session_key),
                    peer_id,
                    name: device_name,
                    last_lan_host: Some(remote_host.clone()),
                };
                Ok::<_, conduit_ffi::ConduitError>((dev, sas_code, remote_host))
            },
            move |r| f.finished(gen, r),
        );
    }

    fn finished(
        self: &Rc<Self>,
        gen: u64,
        r: Result<(PairedDevice, String, String), conduit_ffi::ConduitError>,
    ) {
        // F-01: only the current, uncancelled attempt may store anything.
        if self.generation.get() != gen || self.cancelled.get() {
            return;
        }
        *self.session.borrow_mut() = None;
        let (dev, sas, remote_host) = match r {
            Ok(v) => v,
            Err(e) => {
                self.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
                self.show_error(Problem::Failed, &format!("Pairing failed: {}", error_text(&e)));
                return;
            }
        };
        let summary = PairedSummary {
            peer_id: dev.peer_id.clone(),
            name: dev.name.clone(),
            last_lan_host: Some(remote_host.clone()),
        };
        let f = Rc::clone(self);
        self.ctx.hub.spawn(
            async move {
                let store = SecretStore::open().await;
                let r = store.save_phone(&dev).await.map_err(|e| e.to_string());
                if r.is_ok() {
                    let _ = store.remove_unreadable_legacy().await;
                }
                r
            },
            move |saved: Result<(), String>| match saved {
                Ok(()) => {
                    let name = if summary.name.is_empty() { "your phone".to_owned() } else { summary.name.clone() };
                    f.view.show_paired(&name, &sas);
                    f.awaiting_connect.set(true);
                    let new = PairedSummary {
                        last_lan_host: Some(remote_host).filter(|h| crate::state::is_dialable_lan_host(h)),
                        ..summary
                    };
                    let peer = new.peer_id.clone();
                    let found = session::after_pairing(&f.ctx, new, None, f.again.as_deref());
                    if let session::SamePhone::Ask { peer: old, name } = found {
                        f.ask_same(old, &name, peer);
                    }
                }
                Err(e) => {
                    f.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
                    f.show_error(Problem::Failed, &format!("Paired, but the key couldn't be stored: {e}"));
                }
            },
        );
    }

    fn ask_same(self: &Rc<Self>, old: String, old_name: &str, new: String) {
        self.view.ask_same(old_name);
        let weak = Rc::downgrade(self);
        self.view.same_yes.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade() {
                f.view.same_box.set_visible(false);
                session::same_phone_confirmed(&f.ctx, &old, &new);
            }
        });
        let same_box = self.view.same_box.downgrade();
        self.view.same_no.connect_clicked(move |_| {
            if let Some(b) = same_box.upgrade() {
                b.set_visible(false);
            }
        });
    }

    fn run_countdown(self: &Rc<Self>, gen: u64) {
        let weak = Rc::downgrade(self);
        let left = Cell::new(QR_TTL_SECS);
        self.view.set_countdown(QR_TTL_SECS);
        glib::timeout_add_seconds_local(1, move || {
            let Some(f) = weak.upgrade() else { return glib::ControlFlow::Break };
            if f.generation.get() != gen || f.session.borrow().is_none() {
                return glib::ControlFlow::Break;
            }
            let n = left.get().saturating_sub(1);
            left.set(n);
            if n == 0 {
                f.bump();
                *f.uri.borrow_mut() = None;
                f.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
                f.show_error(Problem::Expired, EXPIRED_TEXT);
                return glib::ControlFlow::Break;
            }
            f.view.set_countdown(n);
            glib::ControlFlow::Continue
        });
    }

    fn show_error(&self, problem: Problem, msg: &str) {
        self.view.show_problem(problem, msg);
    }

    fn close(&self) {
        let owner = OPEN_FLOW.with(|f| f.borrow_mut().take());
        self.cancelled.set(true);
        *self.uri.borrow_mut() = None;
        self.bump();
        self.awaiting_connect.set(false);
        if let Some(id) = self.listener.take() {
            self.ctx.state.unlisten(id);
        }
        if self.ctx.state.with(|d| d.pairing == PairingActivity::Pairing) {
            self.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
        }
        // The caller holds its own upgraded reference, so this is never the last one here.
        drop(owner);
    }
}

// ---------------------------------------------------------------------------------------------
// Code dialog
// ---------------------------------------------------------------------------------------------

struct CodeView {
    dialog: adw::Dialog,
    entry: gtk::Entry,
    field_ring: gtk::Box,
    pair: gtk::Button,
    status: gtk::Box,
    status_icon: gtk::Widget,
    status_spinner: gtk::Spinner,
    status_label: gtk::Label,
}

/// How the code dialog's status line reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodeStatus {
    Hidden,
    Working,
    Problem,
}

const CODE_STEPS: [(&str, &str); 3] = [
    ("On the phone", "Open Conduit and choose Pair with code."),
    ("Over USB", "Plug it in with USB debugging allowed; skip this on Wi-Fi."),
    ("On this computer", "Paste the conduit://pair code and press Pair."),
];

fn build_code_view() -> CodeView {
    if mac::enabled() {
        return sheet::code();
    }
    let (dialog, body) = dialog_frame("Pair via Code", 560);

    let head = gtk::Box::new(gtk::Orientation::Horizontal, space::M + 2);
    let glyph = icon(crate::design::icon::sym::USB, 28, false);
    glyph.set_halign(gtk::Align::Center);
    glyph.set_valign(gtk::Align::Center);
    glyph.add_css_class("cg-accent-ink");
    let orb = GlassSurface::with_child(&glyph);
    orb.set_variant(GlassVariant::Accent);
    orb.set_radius(shape::L_INCREASED);
    orb.set_size_request(60, 60);
    orb.set_valign(gtk::Align::Center);
    head.append(&orb);
    let title = text("Pair with a code", &["cg-headline", "cg-ink-strong"]);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    title.set_valign(gtk::Align::Center);
    head.append(&title);
    body.append(&head);

    let lead = text(
        "For when the phone can’t scan the QR code, or to pair over a USB cable without Wi-Fi.",
        &["cg-body-large", "cg-ink-body"],
    );
    lead.set_margin_top(space::M + 2);
    body.append(&lead);

    let steps = gtk::Box::new(gtk::Orientation::Vertical, space::S);
    steps.set_margin_top(space::L);
    for (i, (where_, what)) in CODE_STEPS.iter().enumerate() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, space::S + 2);
        let dot = gtk::Label::new(Some(&(i + 1).to_string()));
        dot.add_css_class("cg-pair-dot");
        dot.add_css_class("cg-pair-dot-num");
        dot.add_css_class("cg-soft");
        dot.set_size_request(26, 26);
        dot.set_valign(gtk::Align::Start);
        row.append(&dot);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.set_valign(gtk::Align::Center);
        let w = text(where_, &["cg-row-title", "cg-ink-strong"]);
        let d = text(what, &["cg-body", "cg-ink-body"]);
        col.append(&w);
        col.append(&d);
        row.append(&col);
        steps.append(&row);
    }
    body.append(&steps);

    // The code field: a tinted glass slab with the entry and Pair inside it.
    let field_row = gtk::Box::new(gtk::Orientation::Horizontal, space::XS);
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some("conduit://pair?…"));
    entry.set_hexpand(true);
    entry.add_css_class("cg-pair-entry");
    entry.set_input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::NO_EMOJI);
    entry.update_property(&[gtk::accessible::Property::Label("Pairing code")]);
    entry.set_valign(gtk::Align::Center);
    field_row.append(&entry);
    let pair = action_pill(Some(crate::design::icon::sym::LINK), "Pair", PillKind::Primary);
    pair.set_valign(gtk::Align::Center);
    field_row.append(&pair);
    let field = GlassSurface::with_child(&field_row);
    field.set_variant(GlassVariant::Tinted);
    field.set_radius(shape::L_INCREASED + 4.0);
    field.set_padding(6, 6, 6, space::M);
    let field_ring = gtk::Box::new(gtk::Orientation::Vertical, 0);
    field_ring.add_css_class("cg-pair-field-ring");
    field_ring.set_margin_top(space::XL - 4);
    field_ring.append(&field);
    body.append(&field_ring);

    let status = gtk::Box::new(gtk::Orientation::Horizontal, space::XS);
    status.set_margin_top(space::M);
    status.set_margin_start(space::XS);
    let status_icon = icon("error", 18, true);
    status_icon.add_css_class("cg-pair-error");
    status_icon.set_valign(gtk::Align::Start);
    let status_spinner = gtk::Spinner::new();
    status_spinner.set_valign(gtk::Align::Center);
    let status_label = text("", &["cg-label"]);
    status_label.set_hexpand(true);
    status_label.set_accessible_role(gtk::AccessibleRole::Status);
    status.append(&status_icon);
    status.append(&status_spinner);
    status.append(&status_label);
    status.set_visible(false);
    body.append(&status);

    let fine = gtk::Box::new(gtk::Orientation::Horizontal, space::XS);
    fine.set_margin_top(space::L);
    let shield = icon(crate::design::icon::sym::SHIELD, 16, false);
    shield.add_css_class("cg-ink-faint");
    shield.set_valign(gtk::Align::Start);
    fine.append(&shield);
    fine.append(&text(
        "The code is single-use and leaves this window as soon as pairing starts.",
        &["cg-caption", "cg-ink-faint"],
    ));
    body.append(&fine);

    // Pair stays off until the field holds something that looks like a pairing code.
    pair.set_sensitive(false);

    CodeView { dialog, entry, field_ring, pair, status, status_icon, status_spinner, status_label }
}

/// The same dialogs in the new look: a sheet with the words left, the code right, the buttons at the
/// bottom.
mod sheet {
    use super::*;
    use crate::design::mac::{ic, Kind, List, Row, Tint};
    use crate::design::widgets::text as line;

    /// Below this the code stands over the words.
    const STACK_SP: f64 = 560.0;
    const SIDE: i32 = 224;

    /// Title, content, buttons (the main one last).
    fn frame(name: &str, width: i32) -> (adw::Dialog, gtk::Label, gtk::Box, gtk::Box) {
        install_css();
        let col = gtk::Box::new(gtk::Orientation::Vertical, 16);
        col.set_margin_top(20);
        col.set_margin_bottom(20);
        col.set_margin_start(22);
        col.set_margin_end(22);
        let title = line(name, &["mac-title"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        title.set_wrap(true);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
        body.set_vexpand(true);
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        foot.set_halign(gtk::Align::End);
        col.append(&title);
        col.append(&body);
        col.append(&foot);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_propagate_natural_height(true);
        scroll.set_child(Some(&col));
        let d = adw::Dialog::builder().title(name).content_width(width).child(&scroll).build();
        // Breakpoints need a least size; below it the sheet scrolls.
        d.set_width_request(320);
        d.set_height_request(300);
        d.add_css_class("mac-dialog");
        (d, title, body, foot)
    }

    fn closes(b: &gtk::Button, d: &adw::Dialog) {
        let d = d.downgrade();
        b.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    }

    fn wrap(l: gtk::Label) -> gtk::Label {
        mac::wrapped(l)
    }

    pub(super) fn qr() -> (QrView, Vec<adw::Breakpoint>) {
        let (dialog, title, body, foot) = frame("Pair your phone", 640);
        let split = gtk::Box::new(gtk::Orientation::Horizontal, 28);
        body.append(&split);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 14);
        words.set_hexpand(true);
        let rail = StepRail::new();
        words.append(&rail.root);
        let lead = wrap(mac::value(QR_LEAD));
        words.append(&lead);
        let network_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        network_row.append(&mac::muted("Network"));
        let ifaces = gtk::DropDown::from_strings(&[]);
        ifaces.add_css_class("ms-choice");
        ifaces.set_tooltip_text(Some("Network the phone must be on"));
        ifaces.update_property(&[gtk::accessible::Property::Label("Network the phone must be on")]);
        network_row.append(&ifaces);
        words.append(&network_row);
        let firewall_note = wrap(mac::small(""));
        firewall_note.set_selectable(true);
        firewall_note.set_visible(false);
        words.append(&firewall_note);

        // Paired: the state of the connection, and the question about a phone that looks the same.
        let done_actions = gtk::Box::new(gtk::Orientation::Vertical, 14);
        let state = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let done_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        done_dot.add_css_class("mac-dot");
        done_dot.set_valign(gtk::Align::Center);
        let done_status = wrap(mac::strong("Connecting…"));
        state.append(&done_dot);
        state.append(&done_status);
        done_actions.append(&state);
        let same_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let same_question = wrap(mac::strong(""));
        same_box.append(&same_question);
        same_box.append(&wrap(mac::small(SAME_PHONE_BODY)));
        let answers = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        answers.set_margin_top(4);
        let same_yes = mac::button("Same phone", None, Kind::Normal);
        let same_no = mac::button("Another phone", None, Kind::Normal);
        answers.append(&same_yes);
        answers.append(&same_no);
        same_box.append(&answers);
        same_box.set_visible(false);
        done_actions.append(&same_box);
        done_actions.set_visible(false);
        words.append(&done_actions);

        let footnote = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        footnote.append(&wrap(mac::small(
            "The code works once. Keys are made on this computer and your phone and never leave them.",
        )));
        words.append(&footnote);
        split.append(&words);

        // ---- The code, the numbers, or what went wrong ----
        let stack = gtk::Stack::new();
        stack.set_halign(gtk::Align::Center);
        stack.set_valign(gtk::Align::Start);
        let full = SIDE + 12;
        let page = |name: &str| {
            let b = gtk::Box::new(gtk::Orientation::Vertical, 10);
            b.set_size_request(full, -1);
            stack.add_named(&b, Some(name));
            b
        };
        let centred = |l: gtk::Label| {
            l.set_xalign(0.5);
            l.set_justify(gtk::Justification::Center);
            l
        };
        let loading = page("loading");
        let wait = gtk::Box::new(gtk::Orientation::Vertical, 0);
        wait.add_css_class("mp-wait");
        wait.set_size_request(full, full);
        let spinner = gtk::Spinner::new();
        spinner.set_spinning(true);
        spinner.set_vexpand(true);
        spinner.set_valign(gtk::Align::Center);
        spinner.set_size_request(24, 24);
        wait.append(&spinner);
        loading.append(&wait);
        loading.append(&centred(mac::small("Preparing a one-time code…")));

        let code = page("qr");
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("mp-card");
        card.set_halign(gtk::Align::Center);
        let picture = gtk::Picture::new();
        picture.set_size_request(SIDE, SIDE);
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_alternative_text(Some("Pairing QR code"));
        card.append(&picture);
        code.append(&card);
        let timer = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        timer.set_halign(gtk::Align::Center);
        let countdown = line(&countdown_text(QR_TTL_SECS), &["cg-pair-timer"]);
        countdown.set_valign(gtk::Align::Baseline);
        let left = mac::small("left on this code");
        left.set_valign(gtk::Align::Baseline);
        timer.append(&countdown);
        timer.append(&left);
        code.append(&timer);

        let numbers = page("sas");
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 14);
        panel.add_css_class("mp-side");
        panel.set_size_request(full, full);
        let inner = gtk::Box::new(gtk::Orientation::Vertical, 14);
        inner.set_valign(gtk::Align::Center);
        inner.set_vexpand(true);
        let orb_glyph: gtk::Widget = mac::icon(ic::CHECK, 24).weight(2.6).upcast();
        let bead = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bead.add_css_class("cg-pair-bead");
        bead.set_size_request(46, 46);
        bead.set_halign(gtk::Align::Center);
        orb_glyph.set_hexpand(true);
        bead.append(&orb_glyph);
        inner.append(&bead);
        let sas = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        sas.set_halign(gtk::Align::Center);
        sas.set_accessible_role(gtk::AccessibleRole::Img);
        inner.append(&sas);
        inner.append(&centred(mac::small("Match these on your phone")));
        panel.append(&inner);
        numbers.append(&panel);

        let wrong = page("problem");
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        panel.add_css_class("mp-side");
        panel.set_size_request(full, full);
        let inner = gtk::Box::new(gtk::Orientation::Vertical, 12);
        inner.set_valign(gtk::Align::Center);
        inner.set_vexpand(true);
        let problem_orb_glyph: gtk::Widget =
            mac::tinted(glyph::path(Problem::Failed.symbol()), 36, Tint::Muted).weight(1.4).upcast();
        inner.append(&problem_orb_glyph);
        let problem_caption = centred(wrap(mac::small("")));
        inner.append(&problem_caption);
        panel.append(&inner);
        wrong.append(&panel);
        split.append(&stack);

        // ---- Buttons ----
        let usb = "Use a USB cable";
        let cancel = mac::button("Cancel", None, Kind::Normal);
        closes(&cancel, &dialog);
        foot.append(&cancel);
        let listen_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let usb_link = mac::button(usb, None, Kind::Normal);
        let copy_label = gtk::Label::new(Some("Copy code"));
        let copy = mac::button("", None, Kind::Normal);
        copy.set_child(Some(&copy_label));
        copy.set_sensitive(false);
        listen_actions.append(&usb_link);
        listen_actions.append(&copy);
        foot.append(&listen_actions);
        let problem_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let usb_alt = mac::button(usb, None, Kind::Normal);
        let retry = mac::primary("Try again", None);
        retry.connect_clicked(|b| {
            let _ = b.activate_action("qr.retry", None);
        });
        problem_actions.append(&usb_alt);
        problem_actions.append(&retry);
        problem_actions.set_visible(false);
        foot.append(&problem_actions);
        let done = mac::primary("Done", None);
        closes(&done, &dialog);
        foot.append(&done);
        done_actions.bind_property("visible", &done, "visible").sync_create().build();
        done_actions.bind_property("visible", &cancel, "visible").sync_create().invert_boolean().build();

        let stacked = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            STACK_SP,
            adw::LengthUnit::Sp,
        ));
        stacked.add_setter(&split, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        stacked.add_setter(&split, "spacing", Some(&18.to_value()));
        (
            QrView {
                dialog,
                rail,
                title,
                lead,
                network_row,
                ifaces,
                firewall_note,
                listen_actions,
                copy,
                copy_label,
                usb_link,
                problem_actions,
                usb_alt,
                done_actions,
                done_dot,
                done_status,
                same_box,
                same_question,
                same_yes,
                same_no,
                footnote,
                slab: None,
                stack,
                picture,
                countdown,
                orb: None,
                bead,
                orb_glyph,
                orb_anim: RefCell::new(None),
                sas,
                problem_orb_glyph,
                problem_caption,
            },
            vec![stacked],
        )
    }

    pub(super) fn code() -> CodeView {
        let (dialog, _, body, foot) = frame("Pair with a code", 480);
        body.append(&wrap(mac::muted(
            "For when the phone can’t scan the QR code, or to pair over a USB cable without Wi-Fi.",
        )));
        let steps = List::new();
        for (i, (place, what)) in CODE_STEPS.iter().enumerate() {
            let n = line(&(i + 1).to_string(), &["ms-step", "mac-tnum"]);
            n.set_xalign(0.5);
            steps.add(&Row::new(place).subtitle(what).wrap().leading(&n));
        }
        body.append(&steps.root);
        let entry = mac::text_field("conduit://pair?…");
        entry.set_hexpand(true);
        entry.add_css_class("cg-pair-entry");
        entry.set_input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::NO_EMOJI);
        set_accessible_label(&entry, "Pairing code", false);
        let field_ring = gtk::Box::new(gtk::Orientation::Vertical, 0);
        field_ring.add_css_class("cg-pair-field-ring");
        field_ring.append(&entry);
        body.append(&field_ring);
        let status = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let status_icon = glyph::plain("error", 16, false);
        status_icon.add_css_class("cg-pair-error");
        status_icon.set_valign(gtk::Align::Start);
        let status_spinner = gtk::Spinner::new();
        let status_label = wrap(mac::value(""));
        status_label.set_hexpand(true);
        status_label.set_accessible_role(gtk::AccessibleRole::Status);
        status.append(&status_icon);
        status.append(&status_spinner);
        status.append(&status_label);
        status.set_visible(false);
        body.append(&status);
        body.append(&wrap(mac::small("The code is single-use and leaves this window as soon as pairing starts.")));
        let cancel = mac::button("Cancel", None, Kind::Normal);
        closes(&cancel, &dialog);
        let pair = mac::primary("Pair", None);
        pair.set_sensitive(false);
        foot.append(&cancel);
        foot.append(&pair);
        CodeView { dialog, entry, field_ring, pair, status, status_icon, status_spinner, status_label }
    }
}

/// Whether `text` starts like a `conduit://pair` code (scheme case-insensitive). Only the
/// prefix is looked at; the token is never copied.
fn looks_like_pair_code(text: &str) -> bool {
    const PREFIX: &str = "conduit://pair";
    text.trim_start().get(..PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
}

impl CodeView {
    fn set_status(&self, kind: CodeStatus, msg: &str) {
        self.status.set_visible(kind != CodeStatus::Hidden);
        self.status_label.set_text(msg);
        self.status_icon.set_visible(kind == CodeStatus::Problem);
        self.status_spinner.set_visible(kind == CodeStatus::Working);
        self.status_spinner.set_spinning(kind == CodeStatus::Working);
        if kind == CodeStatus::Problem {
            self.status_label.add_css_class("cg-pair-error");
            // The outline marks what is in the field; once the field is empty (a failed
            // attempt clears the single-use code) only the message stays.
            if self.entry.text().trim().is_empty() {
                self.field_ring.remove_css_class("cg-error");
            } else {
                self.field_ring.add_css_class("cg-error");
            }
        } else {
            self.status_label.remove_css_class("cg-pair-error");
            self.field_ring.remove_css_class("cg-error");
        }
    }
}

/// Opens the "paste a conduit://pair code" dialog.
pub fn present_code(ctx: &Ctx) {
    if ctx.state.with(|d| d.pairing != PairingActivity::Idle) {
        return;
    }
    let view = Rc::new(build_code_view());

    let busy = Rc::new(Cell::new(false));
    let go = {
        let ctx = ctx.clone();
        let view = Rc::downgrade(&view);
        let busy = busy.clone();
        move || {
            let Some(v) = view.upgrade() else { return };
            if busy.get() {
                return;
            }
            let uri = Zeroizing::new(v.entry.text().trim().to_owned());
            if uri.is_empty() {
                v.set_status(CodeStatus::Problem, "Enter a conduit://pair code.");
                return;
            }
            if !looks_like_pair_code(&uri) {
                v.set_status(CodeStatus::Problem, "That isn't a conduit://pair code.");
                return;
            }
            // The code is single-use: it leaves the entry as soon as the attempt starts.
            v.entry.set_text("");
            busy.set(true);
            v.pair.set_sensitive(false);
            v.set_status(CodeStatus::Working, "Pairing…");
            ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Pairing);
            let ctx2 = ctx.clone();
            let view = Rc::downgrade(&v);
            let busy = busy.clone();
            let adb = ctx.adb();
            let serial = ctx.phone_serial();
            ctx.hub.spawn(pair_via_code(uri, adb, serial), move |r| {
                busy.set(false);
                let v = view.upgrade();
                if let Some(v) = v.as_ref() {
                    v.pair.set_sensitive(looks_like_pair_code(&v.entry.text()));
                }
                match r {
                    Ok((summary, serial, sas)) => {
                        ctx2.toast(&format!("Paired. Code {sas}"));
                        if let Some(v) = v.as_ref() {
                            v.dialog.close();
                        }
                        let peer = summary.peer_id.clone();
                        let found = session::after_pairing(&ctx2, summary, serial, None);
                        if let session::SamePhone::Ask { peer: old, name } = found {
                            ask_same_phone(&ctx2, old, &name, peer);
                        }
                    }
                    Err(msg) => {
                        ctx2.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
                        if let Some(v) = v.as_ref() {
                            v.set_status(CodeStatus::Problem, &msg);
                        }
                    }
                }
            });
        }
    };
    let go = Rc::new(go);
    {
        let go = go.clone();
        view.pair.connect_clicked(move |_| go());
    }
    view.entry.connect_activate(move |_| go());
    {
        // Pair follows the field; editing (or clearing) it drops a stale red outline.
        let weak = Rc::downgrade(&view);
        view.entry.connect_changed(move |e| {
            let Some(v) = weak.upgrade() else { return };
            v.field_ring.remove_css_class("cg-error");
            v.pair.set_sensitive(!busy.get() && looks_like_pair_code(&e.text()));
        });
    }
    {
        // The dialog owns the view through this handler until it closes.
        let keep = RefCell::new(Some(Rc::clone(&view)));
        view.dialog.connect_closed(move |_| {
            if let Some(v) = keep.borrow_mut().take() {
                v.entry.set_text("");
            }
        });
    }
    view.dialog.present(ctx.window().as_ref());
    view.entry.grab_focus();
}

/// Runs on the hub runtime; returns the phone, the USB serial it was paired over, and the code to
/// compare. Errors are plain sentences without the code or any key.
async fn pair_via_code(
    uri: Zeroizing<String>,
    adb: Option<conduit_adb::Adb>,
    serial: Option<conduit_adb::Serial>,
) -> Result<(PairedSummary, Option<String>, String), String> {
    let mut paired_over = None;
    let parsed = parse_pairing_uri(String::clone(&uri)).map_err(|_| "That isn't a valid conduit://pair code.".to_owned())?;
    let over_usb = parsed.host == "127.0.0.1";
    let mut forward: Option<(conduit_adb::Adb, conduit_adb::Serial, String)> = None;
    if over_usb {
        let adb = adb.ok_or("This code needs USB, but adb wasn't found. Install android-tools (Arch) or adb (Ubuntu).".to_owned())?;
        let serial = match serial {
            Some(s) => s,
            None => adb.resolve_phone().await.map_err(|e| e.to_string())?,
        };
        let spec = format!("tcp:{}", parsed.port);
        adb.run(Some(&serial), &["forward", &spec, &spec], ADB_FORWARD_TIMEOUT)
            .await
            .and_then(|o| o.check())
            .map_err(|e| format!("Couldn't reach the phone over USB: {e}"))?;
        forward = Some((adb, serial, spec));
    }
    let result = conduit_ffi::pair_from_uri(String::clone(&uri), host_name()).await;
    drop(uri);
    if let Some((adb, serial, spec)) = forward {
        paired_over = Some(serial.as_str().to_owned());
        let _ = adb.run(Some(&serial), &["forward", "--remove", &spec], ADB_FORWARD_TIMEOUT).await;
    }
    let creds = result.map_err(|e| format!("Pairing failed: {}", error_text(&e)))?;
    let conduit_ffi::PairedCredentials { session_key, peer_id, device_name, sas_code } = creds;
    let lan_host = if over_usb { None } else { Some(parsed.host.clone()) };
    let dev = PairedDevice {
        secret: Zeroizing::new(session_key),
        peer_id: peer_id.clone(),
        name: device_name.clone(),
        last_lan_host: lan_host.clone(),
    };
    let store = SecretStore::open().await;
    store.save_phone(&dev).await.map_err(|e| format!("Paired, but the key couldn't be stored: {e}"))?;
    let _ = store.remove_unreadable_legacy().await;
    let lan_host = lan_host.filter(|h| crate::state::is_dialable_lan_host(h));
    Ok((PairedSummary { peer_id, name: device_name, last_lan_host: lan_host }, paired_over, sas_code))
}

/// Asks, then unpairs that one phone.
pub fn confirm_unpair(ctx: &Ctx, peer: &str) {
    let phone = ctx.state.with(|d| d.phones.iter().find(|p| p.peer_id == peer).map(|p| p.name.clone()));
    let Some(phone) = phone else { return };
    let alert = adw::AlertDialog::new(
        Some(&format!("Unpair {phone}?")),
        Some("Removes its key from this computer. Other paired phones stay. Pair again to reconnect."),
    );
    alert.add_response("cancel", "Cancel");
    alert.add_response("unpair", "Unpair");
    alert.set_response_appearance("unpair", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    let (ctx2, peer) = (ctx.clone(), peer.to_owned());
    alert.connect_response(None, move |_, r| {
        if r == "unpair" {
            session::unpair(&ctx2, &peer);
        }
    });
    alert.present(ctx.window().as_ref());
}

/// After pairing with a code: is it the phone that is already in the list?
fn ask_same_phone(ctx: &Ctx, old: String, old_name: &str, new: String) {
    let alert = adw::AlertDialog::new(Some(&same_phone_question(old_name)), Some(SAME_PHONE_BODY));
    alert.add_response("other", "Another Phone");
    alert.add_response("same", "Same Phone");
    alert.set_response_appearance("same", adw::ResponseAppearance::Suggested);
    alert.set_close_response("other");
    let ctx2 = ctx.clone();
    alert.connect_response(None, move |_, r| {
        if r == "same" {
            session::same_phone_confirmed(&ctx2, &old, &new);
        }
    });
    alert.present(ctx.window().as_ref());
}

fn same_phone_question(old_name: &str) -> String {
    format!("Is this the same phone as “{old_name}”?")
}

const SAME_PHONE_BODY: &str = "A phone knows only its latest pairing. If it is the same one, the older entry goes.";

// ---------------------------------------------------------------------------------------------
// Local styles (the few things the design system has no class for)
// ---------------------------------------------------------------------------------------------

fn pair_css() -> String {
    format!(
        r#"
dialog.cg-pair-dialog headerbar,
dialog.cg-pair-dialog toolbarview,
dialog.cg-pair-dialog scrolledwindow,
dialog.cg-pair-dialog viewport {{ background-color: transparent; background-image: none; box-shadow: none; }}
dialog.cg-pair-dialog {{ color: @cg_ink; }}
dialog.cg-pair-dialog.floating sheet {{ border-radius: {sheet}px; }}
.cg-pair-rail {{ min-height: 32px; }}
.cg-pair-dot {{
  min-width: 26px; min-height: 26px; border-radius: 999px;
  background-color: @cg_tile; color: @cg_ink_muted;
  box-shadow: inset 0 1px @cg_rim_soft;
}}
.cg-pair-dot-num {{ font-feature-settings: "tnum"; font-size: 13px; font-weight: 600; }}
.cg-pair-dot.cg-soft {{ background-color: @cg_accent_soft; color: @cg_accent_soft_ink; box-shadow: inset 0 0 0 1px @cg_accent_line; }}
.cg-pair-dot.cg-current {{ background-color: @cg_lens_accent; color: @cg_on_accent; box-shadow: inset 0 1px alpha(white, 0.5), 0 0 0 4px @cg_accent_soft; }}
.cg-pair-dot.cg-done {{ background-color: @cg_accent_soft; color: @cg_accent_soft_ink; box-shadow: inset 0 0 0 1px @cg_accent_line; }}
.cg-pair-dot.cg-failed {{ background-color: @cg_error; color: @cg_base; box-shadow: 0 0 0 4px alpha(@cg_error, 0.18); }}
.cg-pair-step {{ font-size: 13.5px; font-weight: 500; color: @cg_ink_muted; }}
.cg-pair-step.cg-current, .cg-pair-step.cg-failed {{ color: @cg_ink_strong; font-weight: 600; }}
.cg-pair-step.cg-done {{ color: @cg_ink_body; }}
.cg-pair-line {{ min-height: 2px; border-radius: 1px; background-color: alpha(@cg_ink, 0.16); }}
.cg-pair-line.cg-done {{ background-color: @cg_lens_accent; }}
.cg-pair-timer {{
  font-feature-settings: "tnum"; font-size: 30px; line-height: 34px;
  font-weight: 600; letter-spacing: 0;
}}
.cg-pair-card {{
  background-color: #ffffff; border-radius: {card}px; padding: {CARD_PAD}px;
  box-shadow: 0 1px alpha(white, 0.6), 0 14px 34px -10px alpha(black, 0.45);
}}
.cg-pair-wait {{ border-radius: {card}px; background-color: @cg_tile; box-shadow: inset 0 1px @cg_rim_soft; }}
.cg-pair-digit {{
  font-family: {MONO_STACK}; font-feature-settings: "tnum"; font-size: 28px; font-weight: 600;
  min-width: 30px; min-height: 48px; border-radius: 11px;
  background-color: @cg_tile; color: @cg_ink_strong;
  box-shadow: inset 0 1px @cg_rim, inset 0 -1px @cg_shade;
}}
.cg-pair-sas.cg-large .cg-pair-digit {{ font-size: 34px; min-width: 38px; min-height: 56px; border-radius: 12px; }}
.cg-pair-bead {{
  border-radius: 999px; background-color: @cg_lens_accent; color: @cg_on_accent;
  box-shadow: inset 0 1px alpha(white, 0.55), inset 0 -2px 4px alpha(black, 0.12), 0 10px 24px alpha(@cg_lens_accent, 0.35);
}}
.cg-pair-bead .cg-symbol {{ color: @cg_on_accent; }}
.cg-pair-error {{ color: @cg_error; }}
.cg-pair-entry, .cg-pair-entry:focus-within {{
  font-family: {MONO_STACK}; font-size: 14px;
  background-color: transparent; box-shadow: none; border: none; outline: none; min-height: 44px;
}}
.cg-pair-field-ring {{ border-radius: 24px; }}
.cg-pair-field-ring.cg-error {{ box-shadow: 0 0 0 2px alpha(@cg_error, 0.75); }}
dropdown.cg-pair-network > button {{ border-radius: 14px; min-height: 40px; background-color: @cg_tile; box-shadow: inset 0 1px @cg_rim_soft; }}
"#,
        card = concentric(TILE_RADIUS, SLAB_PAD as f32, 12.0),
        sheet = shape::WINDOW,
    )
}

fn install_css() {
    if mac::enabled() {
        return crate::ui::mac::style::install();
    }
    if CSS_INSTALLED.with(|c| c.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&pair_css());
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

/// Every state of the two dialogs with made-up content, for pictures.
#[cfg(test)]
pub(crate) fn sample_dialogs() -> Vec<(&'static str, adw::Dialog)> {
    let uri = "conduit://pair?v=3&h=192.168.1.40&p=40117&t=SAMPLE-ONLY-NOT-A-REAL-TOKEN&n=sample";
    let mut out = Vec::new();
    for name in ["qr-loading", "qr-code", "qr-firewall", "qr-paired", "qr-connected", "qr-same", "qr-no-network", "qr-expired"] {
        let v = build_qr_view();
        v.ifaces.set_model(Some(&gtk::StringList::new(&["Wi-Fi · 192.168.1.40", "Ethernet · 10.0.0.12"])));
        match name {
            "qr-loading" => v.show_loading(),
            "qr-code" | "qr-firewall" => {
                if let Some(t) = texture_for(uri) {
                    v.show_code(&t);
                }
                v.set_countdown(94);
                v.set_firewall((name == "qr-firewall").then_some(Firewall::Ufw));
            }
            "qr-paired" | "qr-connected" | "qr-same" => {
                v.show_paired("My phone", "482913");
                if name != "qr-paired" {
                    v.set_connection("Connected · Wi-Fi · 38 ms", true);
                }
                if name == "qr-same" {
                    v.ask_same("Work");
                }
            }
            "qr-no-network" => v.show_problem(
                Problem::NoNetwork,
                "Connect this computer to Wi-Fi, Ethernet or the phone's hotspot / USB tethering, or use Pair via Code over USB.",
            ),
            _ => v.show_problem(Problem::Expired, EXPIRED_TEXT),
        }
        out.push((name, v.dialog));
    }
    let v = build_code_view();
    out.push(("code", v.dialog));
    let v = build_code_view();
    v.entry.set_text("conduit://pair?v=3");
    v.set_status(CodeStatus::Problem, "This code needs USB, but adb wasn't found. Install android-tools (Arch) or adb (Ubuntu).");
    out.push(("code-error", v.dialog));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_has_quiet_zone_and_dark_modules() {
        let (px, side) = qr_rgb("conduit://pair?v=1&h=192.168.1.4&p=40000", 4).expect("qr");
        assert_eq!(px.len(), side * side * 3);
        // Top-left pixel is in the quiet zone (white); the finder pattern starts dark at module 4.
        assert_eq!(&px[0..3], &[0xff, 0xff, 0xff]);
        let o = (4 * 4 * side + 4 * 4) * 3;
        assert_eq!(&px[o..o + 3], &[0, 0, 0]);
    }

    #[test]
    fn countdown_formats() {
        assert_eq!(countdown_text(120), "2:00");
        assert_eq!(countdown_text(65), "1:05");
        assert_eq!(countdown_text(0), "0:00");
    }

    #[test]
    fn pair_code_prefix_gates_the_pair_button() {
        assert!(looks_like_pair_code("conduit://pair?v=3&h=127.0.0.1"));
        assert!(looks_like_pair_code("  CONDUIT://PAIR?v=3"));
        assert!(!looks_like_pair_code(""));
        assert!(!looks_like_pair_code("conduit://pa"));
        assert!(!looks_like_pair_code("https://pair"));
        assert!(!looks_like_pair_code("é"));
    }

    #[test]
    fn hostname_is_never_empty() {
        assert!(!host_name().is_empty());
    }

    #[test]
    fn sas_groups_in_threes() {
        assert_eq!(sas_groups("482913"), vec!["482", "913"]);
        assert_eq!(sas_groups("482 913"), vec!["482", "913"]);
        assert_eq!(sas_groups("48-29"), vec!["482", "9"]);
        assert!(sas_groups("  ").is_empty());
        assert_eq!(sas_spoken("482 913"), "Verification code 4 8 2 9 1 3");
    }

    #[test]
    fn local_css_parses_cleanly() {
        let css = pair_css();
        assert!(css.contains(".cg-pair-digit"));
        // Balanced braces: the format string escaped every literal brace.
        assert_eq!(css.matches('{').count(), css.matches('}').count());
    }

    /// Design QA: renders both dialogs in every state over a Lens window to
    /// `$CONDUIT_SNAPSHOT_DIR/pairing-*.png`. Needs a display (Broadway works); run with
    /// `cargo test -p conduit-gtk pairing_snapshots -- --ignored --test-threads=1`.
    #[test]
    #[ignore = "renders PNGs; needs a display and CONDUIT_SNAPSHOT_DIR"]
    fn pairing_snapshots() {
        use crate::design::snapshot;
        let Some(dir) = snapshot::dir() else { return };
        gtk::init().expect("gtk init");
        adw::init().expect("adw init");
        snapshot::freeze_motion();
        let sm = adw::StyleManager::default();
        crate::design::install_standalone(crate::theme::roles::MonetPreset::PixelBlue);
        std::fs::create_dir_all(&dir).expect("snapshot dir");
        install_css();
        let mock = gtk::CssProvider::new();
        mock.load_from_string(&format!(
            ".cg-pair-mock-sheet {{ border-radius: {}px; background-color: @cg_base; box-shadow: 0 30px 80px alpha(black, 0.5); }}\n\
             .cg-pair-mock-dim {{ background-color: alpha(black, 0.4); }}",
            shape::WINDOW
        ));
        if let Some(d) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &mock, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 4);
        }

        fn find_type(w: &gtk::Widget, t: glib::Type) -> Option<gtk::Widget> {
            if w.type_().is_a(t) {
                return Some(w.clone());
            }
            let mut c = w.first_child();
            while let Some(x) = c {
                if let Some(f) = find_type(&x, t) {
                    return Some(f);
                }
                c = x.next_sibling();
            }
            None
        }

        fn pump(ms: u64) {
            let ctx = glib::MainContext::default();
            let end = std::time::Instant::now() + Duration::from_millis(ms);
            while std::time::Instant::now() < end {
                while ctx.iteration(false) {}
                std::thread::sleep(Duration::from_millis(8));
            }
        }

        fn build(state: &str, sample_uri: &str) -> (Option<gtk::Widget>, i32, Vec<adw::Breakpoint>) {
            if state.starts_with("qr") {
                let (v, bps) = build_qr_parts();
                v.ifaces.set_model(Some(&gtk::StringList::new(&["Wi-Fi · 192.168.1.40", "Ethernet · 10.0.0.12"])));
                v.ifaces.set_sensitive(true);
                match state {
                    "qr-loading" => v.show_loading(),
                    "qr-code" => {
                        if let Some(t) = texture_for(sample_uri) {
                            v.show_code(&t);
                        }
                        v.set_countdown(94);
                    }
                    "qr-paired" => v.show_paired("V2437", "482913"),
                    "qr-connected" => {
                        v.show_paired("V2437", "482913");
                        v.set_connection("Connected · USB · 3 ms", true);
                    }
                    "qr-same-phone" => {
                        v.show_paired("V2437", "482913");
                        v.set_connection("Connected · USB · 3 ms", true);
                        v.ask_same("Work");
                    }
                    "qr-no-network" => v.show_problem(
                        Problem::NoNetwork,
                        "Connect this computer to Wi-Fi, Ethernet or the phone's hotspot / USB tethering, \
                         or use Pair via Code over USB.",
                    ),
                    _ => v.show_problem(Problem::Expired, EXPIRED_TEXT),
                }
                let c = v.dialog.child();
                v.dialog.set_child(None::<&gtk::Widget>);
                (c, v.dialog.content_width(), bps)
            } else {
                let v = build_code_view();
                if state == "code-error" {
                    v.set_status(CodeStatus::Problem, "This code needs USB, but adb wasn't found. Install android-tools (Arch) or adb (Ubuntu).");
                }
                let c = v.dialog.child();
                v.dialog.set_child(None::<&gtk::Widget>);
                (c, v.dialog.content_width(), Vec::new())
            }
        }

        /// Renders one state; with `sheet_h` unset only measures. Returns the natural height.
        fn shoot(state: &str, w: i32, h: i32, sheet_h: Option<i32>, dir: &std::path::Path, scheme: &str, uri: &str) -> i32 {
            let win = adw::Window::new();
            crate::design::style_window(&win);
            let page = crate::design::widgets::surface::EmptyState::new(
                crate::design::icon::sym::LINK_OFF,
                "No phone connected",
                "Pair a phone to see it here.",
                None,
            );
            // Broadway never ticks the dialog's open animation, so the sheet is mocked: the
            // dialog's content in a breakpoint bin of the size libadwaita gives it, over a
            // dimmed window.
            let overlay = gtk::Overlay::new();
            overlay.set_child(Some(&AmbientLayer::wrap(&page.root)));
            let dim = gtk::Box::new(gtk::Orientation::Vertical, 0);
            dim.add_css_class("cg-pair-mock-dim");
            overlay.add_overlay(&dim);
            let bin = adw::BreakpointBin::new();
            bin.add_css_class("cg-pair-mock-sheet");
            bin.set_overflow(gtk::Overflow::Hidden);
            bin.set_halign(gtk::Align::Center);
            bin.set_valign(gtk::Align::Center);
            overlay.add_overlay(&bin);
            win.set_content(Some(&overlay));
            win.set_size_request(w, h);
            win.set_default_size(w, h);
            let (content, content_w, breakpoints) = build(state, uri);
            let sheet_w = content_w.min(w - 2 * 36);
            let sheet_h_px = sheet_h.unwrap_or(h - 2 * 36).min(h - 2 * 36);
            // Fill with margins: an exact size whatever the content's natural size says.
            bin.set_halign(gtk::Align::Fill);
            bin.set_valign(gtk::Align::Fill);
            bin.set_margin_start((w - sheet_w) / 2);
            bin.set_margin_end(w - sheet_w - (w - sheet_w) / 2);
            bin.set_margin_top((h - sheet_h_px) / 2);
            bin.set_margin_bottom(h - sheet_h_px - (h - sheet_h_px) / 2);
            bin.set_size_request(1, 1);
            bin.set_child(content.as_ref());
            for bp in breakpoints {
                bin.add_breakpoint(bp);
            }
            // Only the close button, as in a dialog; a live retry action.
            if let Some(hb) = content.as_ref().and_then(|c| find_type(c, adw::HeaderBar::static_type())) {
                if let Ok(hb) = hb.downcast::<adw::HeaderBar>() {
                    hb.set_decoration_layout(Some(":close"));
                }
            }
            let group = gtk::gio::SimpleActionGroup::new();
            group.add_action(&gtk::gio::SimpleAction::new("retry", None));
            if let Some(c) = content.as_ref() {
                c.insert_action_group("qr", Some(&group));
            }
            win.present();
            for _ in 0..40 {
                pump(100);
                if win.is_mapped() && bin.width() > 0 {
                    break;
                }
            }
            pump(if sheet_h.is_some() { 2000 } else { 1500 });
            let nat_h = content.as_ref().map(|c| c.measure(gtk::Orientation::Vertical, sheet_w).1).unwrap_or(400);
            if sheet_h.is_some() {
                let path = dir.join(format!("pairing-{state}-{w}x{h}-{scheme}.png"));
                if let Err(e) = snapshot::save(&win, &path, None) {
                    eprintln!("snapshot {state}: {e}");
                }
            }
            win.destroy();
            pump(100);
            nat_h
        }

        // Labelled sample data: a made-up URI, never a real pairing.
        let sample_uri = "conduit://pair?v=3&h=192.168.1.40&p=40117&t=SAMPLE-ONLY-NOT-A-REAL-TOKEN&n=sample";
        let states: [&str; 9] = [
            "qr-loading",
            "qr-code",
            "qr-paired",
            "qr-connected",
            "qr-same-phone",
            "qr-no-network",
            "qr-expired",
            "code-idle",
            "code-error",
        ];
        for (scheme, cs) in snapshot::schemes(std::env::var(snapshot::ENV_SCHEMES).ok().as_deref()) {
            sm.set_color_scheme(cs);
            pump(300);
            for (w, h) in snapshot::SIZES {
                for state in states {
                    // Pass 1 finds the sheet's natural height once its breakpoints apply;
                    // pass 2 renders at that height (Broadway does not relayout after a
                    // size change without a browser attached).
                    let nat_h = shoot(state, w, h, None, &dir, scheme, sample_uri);
                    // A frame that lands before the first layout renders empty: retry those.
                    let path = dir.join(format!("pairing-{state}-{w}x{h}-{scheme}.png"));
                    for _ in 0..3 {
                        shoot(state, w, h, Some(nat_h), &dir, scheme, sample_uri);
                        if std::fs::metadata(&path).map(|m| m.len() > 40_000).unwrap_or(false) {
                            break;
                        }
                    }
                }
            }
        }
    }
}
