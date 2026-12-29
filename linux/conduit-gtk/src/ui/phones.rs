//! The phone switcher: every paired phone, what it is doing, and one click to switch to it.
//!
//! [`popover`] is what the status pill opens; [`present`] shows the same list as a dialog for the
//! places that have nothing to anchor to (the command bar). Settings shows the phones as rows of its first
//! group ([`setting_rows`]), the other look the list itself ([`list`]). The tray and the command bar get one entry per phone ([`tray_entries`],
//! [`register_commands`]). All of them end up in [`switch`], which asks first only when a file
//! transfer would be cut off.
//!
//! Every line says what is known: "Connected by cable", "Nearby" (it advertises itself on
//! this network right now), "On the cable" (a serial an authenticated session proved), else
//! when it was last seen. A battery level that is not live is marked as such. Under the list stands
//! what else is known of the phone in use: its Android, the delay, how warm it is.

use crate::design::icon::sym;
use crate::design::mac;
use crate::design::tokens::space;
use crate::design::widgets::command::CommandBar;
use crate::design::widgets::lens::centre_in_tile;
use crate::design::widgets::pixel::{PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::design::demo;
use crate::session;
use crate::state::{phone_line, Changes, ListenerId, PairingActivity, PhoneInfo, StateData};
use crate::ui::home::{android_release, face};
use crate::ui::mac::glyph;
use crate::ui::settings::{Health, SettingRow, StatusChip};
use crate::ui::{pairing, Ctx, SurfaceCommand};
use conduit_scrcpy::pcmode::PcModePhase;
use conduit_scrcpy::session::SessionKey;
use adw::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Width of the popover's and the dialog's list (px).
const WIDTH: i32 = 348;
const MAX_NAME: usize = 40;

// ---------------------------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------------------------

/// What a switch would end on the phone in use, as the Mac names it.
pub fn running(ctx: &Ctx) -> Vec<&'static str> {
    let s = crate::scrcpy_ui::existing();
    let pc_mode = s.as_ref().is_some_and(|s| s.pcmode.phase() != PcModePhase::Idle);
    let recording = s.as_ref().is_some_and(|s| s.camera.is_recording());
    // PC Mode's own session is named already.
    let windows = s.as_ref().is_some_and(|s| s.sessions().iter().any(|(k, _)| *k != SessionKey::Desktop))
        || crate::mirror::is_screen_running()
        || (!pc_mode && crate::embed::activity().0);
    let transfers = ctx.hub.client().is_some_and(|c| !c.vfs_active_transfers().is_empty());
    what_ends(pc_mode, recording, windows, transfers)
}

fn what_ends(pc_mode: bool, recording: bool, windows: bool, transfers: bool) -> Vec<&'static str> {
    let all = [(pc_mode, "PC Mode"), (recording, "the recording"), (windows, "the phone's windows"), (transfers, "the file transfer")];
    all.into_iter().filter(|(on, _)| *on).map(|(_, name)| name).collect()
}

/// `a`, `a and b`, `a, b, and c`.
pub(super) fn listed(parts: &[&str]) -> String {
    match parts {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [one, two] => format!("{one} and {two}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// Switches to `peer`. What runs on the phone in use ends with that, so it is asked about.
pub fn switch(ctx: &Ctx, peer: &str) {
    let active = ctx.state.with(|d| d.paired_summary().is_some_and(|p| p.peer_id == peer));
    let ends = if active { Vec::new() } else { running(ctx) };
    if ends.is_empty() {
        return session::switch_to(ctx, peer);
    }
    let (from, to) = ctx.state.with(|d| {
        let to = d.phones.iter().find(|p| p.peer_id == peer).map(|p| p.name.clone());
        (d.phone_name(), to.unwrap_or_default())
    });
    let alert = adw::AlertDialog::new(
        Some(&format!("Switch to {to}?")),
        Some(&format!("This ends {} on {from}.", listed(&ends))),
    );
    alert.add_response("stay", "Stay");
    alert.add_response("switch", "End and Switch");
    alert.set_response_appearance("switch", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("stay"));
    alert.set_close_response("stay");
    let (ctx2, peer) = (ctx.clone(), peer.to_owned());
    alert.connect_response(Some("switch"), move |_, _| session::switch_to(&ctx2, &peer));
    // From the tray the window may be hidden.
    if ctx.window().is_none_or(|w| !w.is_visible()) {
        ctx.app.activate();
    }
    alert.present(ctx.front_window().as_ref());
}

/// The tray's "Switch to …" (see [`crate::tray::phone_key`]).
pub fn switch_by_key(ctx: &Ctx, key: u64) {
    let peer = ctx.state.with(|d| d.phones.iter().find(|p| crate::tray::phone_key(&p.peer_id) == key).map(|p| p.peer_id.clone()));
    if let Some(peer) = peer {
        switch(ctx, &peer);
    }
}

/// The peer id of the `n`th phone of the list (from 1), `None` when it is already the active one.
fn nth(d: &StateData, n: u8) -> Result<Option<String>, String> {
    let p = usize::from(n).checked_sub(1).and_then(|i| d.phones.get(i)).ok_or_else(|| match d.phones.len() {
        0 => "No phone is paired yet".to_owned(),
        1 => format!("There is no phone {n}: only one is paired"),
        have => format!("There is no phone {n}: {have} are paired"),
    })?;
    let active = d.paired_summary().is_some_and(|a| a.peer_id == p.peer_id);
    Ok((!active).then(|| p.peer_id.clone()))
}

/// Puts the switcher behind the phone pill in the window header and connects its shortcuts:
/// Ctrl+P opens it, Alt+1 to 9 switch by position in the list. Called once, by the window.
pub fn install(ctx: &Ctx) {
    ctx.set_phone_switcher(&popover(ctx));
    let c = ctx.clone();
    ctx.connect_surface(SurfaceCommand::PhoneSwitcher, move || {
        // Without the header (video on the whole window) there is no pill to open it from.
        if !c.open_phone_switcher() {
            present(&c);
        }
        Ok(())
    });
    for n in 1..=9 {
        let c = ctx.clone();
        ctx.connect_surface(SurfaceCommand::Phone(n), move || {
            if let Some(peer) = c.state.with(|d| nth(d, n))? {
                switch(&c, &peer);
            }
            Ok(())
        });
    }
}

/// The other phones for the tray menu: peer id, and `Work · Nearby`. Without a time: a menu is
/// not redrawn every minute.
pub fn tray_entries(d: &StateData) -> Vec<(String, String)> {
    d.other_phones()
        .map(|p| {
            let state = if p.on_cable {
                " · On the cable"
            } else if p.nearby {
                " · Nearby"
            } else {
                ""
            };
            (p.peer_id.clone(), format!("{}{state}", p.name))
        })
        .collect()
}

/// Asks for a name; an empty one goes back to the phone's own.
fn ask_rename(ctx: &Ctx, peer: &str) {
    let Some(phone) = ctx.state.with(|d| d.phones.iter().find(|p| p.peer_id == peer).cloned()) else { return };
    let own = phone.model.clone().unwrap_or_else(|| phone.name.clone());
    let alert = adw::AlertDialog::new(Some("Rename phone"), None);
    let entry = gtk::Entry::new();
    entry.set_text(&phone.name);
    entry.set_placeholder_text(Some(&own));
    entry.set_max_length(MAX_NAME as i32);
    entry.set_activates_default(true);
    entry.update_property(&[gtk::accessible::Property::Label("Name on this computer")]);
    alert.set_extra_child(Some(&entry));
    alert.add_response("cancel", "Cancel");
    alert.add_response("save", "Rename");
    alert.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    alert.set_default_response(Some("save"));
    alert.set_close_response("cancel");
    let (ctx2, peer, shown) = (ctx.clone(), peer.to_owned(), phone.name);
    let field = entry.clone();
    alert.connect_response(Some("save"), move |_, _| {
        let name = field.text();
        if name.trim() != shown {
            session::rename(&ctx2, &peer, name.trim());
        }
    });
    alert.present(ctx.front_window().as_ref());
    entry.grab_focus();
}

// ---------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------

/// How a phone's dot looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dot {
    Live,
    Here,
    Away,
}

/// What one row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RowView {
    peer: String,
    name: String,
    line: String,
    dot: Dot,
    /// `82 %`, and whether that is the current reading.
    battery: Option<(String, bool)>,
    active: bool,
    /// It refuses this computer's key: only pairing again helps.
    rejected: bool,
}

fn row_view(d: &StateData, p: &PhoneInfo, now_ms: i64) -> RowView {
    let active = d.active_phone().is_some_and(|a| a.peer_id == p.peer_id);
    let live = active && d.is_active();
    let rejected = active && !live && d.session.problem == Some(conduit_ffi::ConnectionProblem::AuthRejected);
    RowView {
        peer: p.peer_id.clone(),
        name: p.name.clone(),
        line: match face::word(d) {
            _ if rejected => "Needs pairing again".to_owned(),
            _ if !active => phone_line(d, p, now_ms),
            _ if live => face::connected_words(d),
            "Not connected" => face::not_connected(d, now_ms),
            word => word.to_owned(),
        },
        dot: if live {
            Dot::Live
        } else if p.nearby || p.on_cable {
            Dot::Here
        } else {
            Dot::Away
        },
        battery: p.battery.map(|(pct, _)| (format!("{pct}%"), live && !d.telemetry_stale)),
        active,
        rejected,
    }
}

/// "Android 16 · 3 ms delay · 31 °C", while the phone in use is connected.
fn facts(d: &StateData) -> Option<String> {
    let mut parts = Vec::new();
    if d.is_active() {
        parts.extend(d.session.peer.as_ref().and_then(|p| android_release(p.sdk_int)).map(|v| format!("Android {v}")));
        parts.extend(d.latency_ms.map(|ms| format!("{ms} ms delay")));
        let warm = d.telemetry.as_ref().filter(|t| !d.telemetry_stale && t.battery.temp_tenths_c != 0);
        parts.extend(warm.map(|t| format!("{:.0} °C", f64::from(t.battery.temp_tenths_c) / 10.0)));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn row_views(d: &StateData) -> Vec<RowView> {
    if demo::enabled() {
        return demo_rows();
    }
    let now = crate::features::policy::now_ms();
    d.phones.iter().map(|p| row_view(d, p, now)).collect()
}

/// Labelled sample phones for design runs (`CONDUIT_DEMO=1`).
fn demo_rows() -> Vec<RowView> {
    let row = |name: &str, line: &str, dot, battery: Option<(&str, bool)>, active| RowView {
        peer: name.to_owned(),
        name: name.to_owned(),
        line: line.to_owned(),
        dot,
        battery: battery.map(|(b, live)| (b.to_owned(), live)),
        active,
        rejected: false,
    };
    vec![
        row(demo::LENS_MODEL, "Connected by cable", Dot::Live, Some(("82%", true)), true),
        row("Work (sample)", "Nearby", Dot::Here, Some(("61%", false)), false),
        row("Old phone (sample)", "Last seen 3 days ago", Dot::Away, None, false),
    ]
}

/// The widgets of one row; texts change in place so focus and hover survive an update.
struct Row {
    root: gtk::Box,
    main: gtk::Button,
    tile: gtk::Box,
    name: gtk::Label,
    dot: gtk::Box,
    line: gtk::Label,
    battery: gtk::Label,
    check: gtk::Widget,
}

impl Row {
    fn new(list: &Rc<List>, peer: &str) -> Row {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        root.add_css_class("cg-ph-row");
        let main = gtk::Button::new();
        main.add_css_class("cg-ph-main");
        main.set_hexpand(true);
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tile.set_valign(gtk::Align::Center);
        let glyph = glyph::icon(sym::PHONE, if mac::enabled() { 22 } else { 20 }, false);
        tile.append(&glyph);
        if !mac::enabled() {
            tile.add_css_class("cg-icon-tile");
            tile.set_size_request(40, 40);
            centre_in_tile(&tile, &glyph);
        }
        b.append(&tile);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let name = text("", &["cg-row-title", "cg-ink-strong", "cg-ph-name"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&name);
        let state = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("cg-ph-dot");
        dot.set_valign(gtk::Align::Center);
        state.append(&dot);
        let line = text("", &["cg-caption", "cg-ink-muted", "cg-numeric", "cg-ph-line"]);
        line.set_ellipsize(gtk::pango::EllipsizeMode::End);
        state.append(&line);
        col.append(&state);
        b.append(&col);
        let battery = text("", &["cg-caption", "cg-numeric", "cg-ph-battery"]);
        battery.set_valign(gtk::Align::Center);
        b.append(&battery);
        let check = glyph::plain(sym::CHECK, if mac::enabled() { 16 } else { 18 }, false);
        check.add_css_class(if mac::enabled() { "mac-t-link" } else { "cg-accent-ink" });
        check.set_valign(gtk::Align::Center);
        b.append(&check);
        main.set_child(Some(&b));
        root.append(&main);

        {
            let (weak, peer) = (Rc::downgrade(list), peer.to_owned());
            main.connect_clicked(move |_| {
                let Some(l) = weak.upgrade() else { return };
                (l.close)();
                if demo::enabled() {
                    return;
                }
                let rejected = l.shown.borrow().iter().any(|v| v.peer == peer && v.rejected);
                if rejected {
                    pairing::present_again(&l.ctx, &peer);
                } else {
                    switch(&l.ctx, &peer);
                }
            });
        }
        let close = {
            let weak = Rc::downgrade(list);
            move || {
                if let Some(l) = weak.upgrade() {
                    (l.close)();
                }
            }
        };
        root.append(&more_button(&list.ctx, peer, close));
        Row { root, main, tile, name, dot, line, battery, check }
    }

    fn set(&self, v: &RowView) {
        self.name.set_text(&v.name);
        self.line.set_text(&v.line);
        for (class, on) in [("cg-live", v.dot == Dot::Live), ("cg-here", v.dot == Dot::Here)] {
            set_class(&self.dot, class, on);
        }
        set_class(&self.tile, "cg-accent", v.active);
        set_class(&self.root, "cg-active", v.active);
        self.check.set_opacity(if v.active { 1.0 } else { 0.0 });
        self.battery.set_visible(v.battery.is_some());
        let mut spoken = format!("{}, {}", v.name, v.line);
        if let Some((pct, live)) = &v.battery {
            self.battery.set_text(pct);
            set_class(&self.battery, "cg-stale", !*live);
            self.battery.set_tooltip_text((!*live).then_some("Battery when it was last connected"));
            spoken.push_str(&format!(", battery {pct}{}", if *live { "" } else { " when last connected" }));
        }
        let hint = match (v.active, v.rejected) {
            (_, true) => "Pair this phone again".to_owned(),
            (true, _) => v.name.clone(),
            _ => format!("Switch to {}", v.name),
        };
        self.main.set_tooltip_text(Some(&hint));
        set_accessible_label(&self.main, &spoken, false);
    }
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

/// Rename, Pair again, Unpair; `close` closes what the button is in first.
fn more_button(ctx: &Ctx, peer: &str, close: impl Fn() + 'static) -> gtk::MenuButton {
    let mb = gtk::MenuButton::new();
    mb.add_css_class("cg-ph-more");
    mb.set_valign(gtk::Align::Center);
    mb.set_child(Some(&glyph::plain(sym::MORE, 18, false)));
    mb.set_tooltip_text(Some("Rename or unpair"));
    mb.update_property(&[gtk::accessible::Property::Label("Rename or unpair")]);
    let pop = plain_popover();
    let close = Rc::new(close);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    type Act = fn(&Ctx, &str);
    let items: [(&str, &str, bool, Act); 3] = [
        ("edit", "Rename…", false, ask_rename),
        (sym::LINK, "Pair again…", false, pairing::present_again),
        (sym::LINK_OFF, "Unpair…", true, pairing::confirm_unpair),
    ];
    for (symbol, label, danger, act) in items {
        let b = menu_row(symbol, label, "");
        set_class(&b, "cg-danger", danger);
        let (ctx, peer, pop, close) = (ctx.clone(), peer.to_owned(), pop.downgrade(), Rc::clone(&close));
        b.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            close();
            if !demo::enabled() {
                act(&ctx, &peer);
            }
        });
        col.append(&b);
    }
    pop.set_child(Some(&col));
    mb.set_popover(Some(&pop));
    mb
}

/// A popover in the look of the switcher, without an arrow. Home's menus use it too.
pub(super) fn plain_popover() -> gtk::Popover {
    install_css();
    let pop = gtk::Popover::new();
    pop.add_css_class("cg-phones");
    pop.set_has_arrow(false);
    pop
}

/// One row of such a menu: symbol, label and an optional quiet second line.
pub(super) fn menu_row(symbol: &str, label: &str, sub: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cg-ph-menu");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let glyph = glyph::plain(symbol, if mac::enabled() { 18 } else { 20 }, false);
    glyph.set_valign(gtk::Align::Center);
    row.append(&glyph);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_valign(gtk::Align::Center);
    let title = text(label, &["cg-label", "cg-ph-menu-title"]);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    col.append(&title);
    if !sub.is_empty() {
        let l = text(sub, &["cg-caption", "cg-ink-muted"]);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&l);
    }
    row.append(&col);
    b.set_child(Some(&row));
    set_accessible_label(&b, &if sub.is_empty() { label.to_owned() } else { format!("{label}. {sub}") }, false);
    b
}

// ---------------------------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------------------------

struct List {
    ctx: Ctx,
    root: gtk::Box,
    rows_box: gtk::Box,
    facts: gtk::Label,
    note: gtk::Label,
    add: gtk::Button,
    /// Connect or Disconnect, in the switcher only (Settings has the list without it).
    link: Option<gtk::Button>,
    rows: RefCell<Vec<Row>>,
    shown: RefCell<Vec<RowView>>,
    listener: Cell<Option<ListenerId>>,
    /// Closes whatever shows the list, before an action opens something else.
    close: Box<dyn Fn()>,
}

impl List {
    fn new(ctx: &Ctx, with_link: bool, close: impl Fn() + 'static) -> Rc<List> {
        install_css();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let rows_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        root.append(&rows_box);
        let line = || {
            let l = text("", &["cg-caption", "cg-ink-muted", "cg-numeric", "cg-ph-note"]);
            l.set_wrap(true);
            l.set_margin_start(space::M);
            l.set_margin_end(space::M);
            l.set_margin_top(space::S);
            l.set_margin_bottom(space::XS);
            l.set_max_width_chars(40);
            root.append(&l);
            l
        };
        let (facts, note) = (line(), line());
        let rule = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        rule.add_css_class("cg-ph-rule");
        root.append(&rule);
        let link = with_link.then(|| {
            let b = menu_row(sym::LINK_OFF, "Disconnect", "");
            root.append(&b);
            b
        });
        let add = menu_row(sym::ADD, "Pair a phone", "");
        root.append(&add);
        let list = Rc::new(List {
            ctx: ctx.clone(),
            root,
            rows_box,
            facts,
            note,
            add,
            link,
            rows: RefCell::new(Vec::new()),
            shown: RefCell::new(Vec::new()),
            listener: Cell::new(None),
            close: Box::new(close),
        });
        {
            let weak = Rc::downgrade(&list);
            list.add.connect_clicked(move |_| {
                if let Some(l) = weak.upgrade() {
                    (l.close)();
                    if !demo::enabled() {
                        pairing::present_qr(&l.ctx);
                    }
                }
            });
        }
        if let Some(b) = &list.link {
            let weak = Rc::downgrade(&list);
            b.connect_clicked(move |_| {
                if let Some(l) = weak.upgrade() {
                    (l.close)();
                    if !demo::enabled() {
                        session::toggle_connection(&l.ctx);
                    }
                }
            });
        }
        // The widget owns the list; it listens only while it is on screen.
        let l = Rc::clone(&list);
        list.root.connect_map(move |_| l.shown_again());
        let weak = Rc::downgrade(&list);
        list.root.connect_unmap(move |_| {
            if let Some(l) = weak.upgrade() {
                l.stop_listening();
            }
        });
        list.render();
        list
    }

    fn shown_again(self: &Rc<Self>) {
        self.render();
        if demo::enabled() {
            return;
        }
        // Someone is looking: ask who is really still nearby.
        session::recheck_phones();
        let weak = Rc::downgrade(self);
        let id = self.ctx.state.listen(move |_, ch| {
            let relevant = Changes::PHONES
                | Changes::PAIRING
                | Changes::SESSION
                | Changes::LATENCY
                | Changes::USB
                | Changes::TELEMETRY;
            if !ch.contains(relevant) {
                return;
            }
            // Deferred: listeners must not re-enter AppState.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(l) = weak.upgrade() {
                    l.render();
                }
            });
        });
        self.stop_listening();
        self.listener.set(Some(id));
    }

    fn stop_listening(&self) {
        if let Some(id) = self.listener.take() {
            self.ctx.state.unlisten(id);
        }
    }

    fn render(self: &Rc<Self>) {
        let (note, busy, paired, stopped) = self.ctx.state.with(|d| {
            (d.cable_note(), d.pairing != PairingActivity::Idle, d.is_paired() || demo::enabled(), link_stopped(d))
        });
        if let Some(b) = &self.link {
            b.set_visible(paired);
            let stopped = stopped && !demo::enabled();
            set_menu_row(b, if stopped { sym::LINK } else { sym::LINK_OFF }, if stopped { "Connect" } else { "Disconnect" });
        }
        let facts = self.ctx.state.with(facts).filter(|_| self.link.is_some());
        self.facts.set_visible(facts.is_some());
        self.facts.set_text(facts.as_deref().unwrap_or_default());
        self.note.set_visible(note.is_some());
        self.note.set_text(note.as_deref().unwrap_or_default());
        self.root.set_sensitive(!busy);
        let next = self.ctx.state.with(row_views);
        if *self.shown.borrow() == next {
            return;
        }
        let same = {
            let shown = self.shown.borrow();
            shown.len() == next.len() && shown.iter().zip(&next).all(|(a, b)| a.peer == b.peer)
        };
        if !same {
            while let Some(c) = self.rows_box.first_child() {
                self.rows_box.remove(&c);
            }
            let rows: Vec<Row> = next.iter().map(|v| Row::new(self, &v.peer)).collect();
            for r in &rows {
                self.rows_box.append(&r.root);
            }
            *self.rows.borrow_mut() = rows;
        }
        for (r, v) in self.rows.borrow().iter().zip(&next) {
            r.set(v);
        }
        *self.shown.borrow_mut() = next;
    }
}

/// Nothing is connected or looking for the phone, so Connect is what helps.
fn link_stopped(d: &StateData) -> bool {
    !d.client_alive || d.session.state == conduit_ffi::ConnState::Disconnected
}

/// Changes the symbol and label of a [`menu_row`].
fn set_menu_row(b: &gtk::Button, symbol: &str, label: &str) {
    let Some(row) = b.child() else { return };
    if let Some(i) = row.first_child() {
        glyph::set(&i, symbol);
    }
    if let Some(l) = row.last_child().and_then(|c| c.first_child()).and_downcast::<gtk::Label>() {
        l.set_text(label);
    }
    set_accessible_label(b, label, false);
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

/// One phone in Settings' first group.
struct Paired {
    view: RowView,
    row: SettingRow,
    chip: StatusChip,
    battery: gtk::Label,
    /// Unpair and Use this phone, for a phone that is not in use.
    others: [gtk::Button; 2],
}

impl Paired {
    fn new(ctx: &Ctx, view: &RowView) -> Paired {
        let row = SettingRow::new(Some(sym::PHONE), &view.name, "");
        row.row.set_activatable(false);
        row.row.set_focusable(false);
        let battery = text("", &["cg-caption", "cg-numeric", "cg-ink-muted"]);
        let chip = StatusChip::plain();
        let unpair = PillButton::new(sym::LINK_OFF, "Unpair", Role::Surface).button;
        let switch_to = PillButton::new("swap_vert", "Use this phone", Role::Surface).button;
        for w in [chip.root.upcast_ref::<gtk::Widget>(), unpair.upcast_ref(), switch_to.upcast_ref()] {
            row.append_trailing(w);
        }
        row.append_end(&battery);
        row.append_end(&more_button(ctx, &view.peer, || {}));
        let (c, peer) = (ctx.clone(), view.peer.clone());
        unpair.connect_clicked(move |_| {
            if !demo::enabled() {
                pairing::confirm_unpair(&c, &peer);
            }
        });
        let (c, peer) = (ctx.clone(), view.peer.clone());
        switch_to.connect_clicked(move |_| {
            if !demo::enabled() {
                switch(&c, &peer);
            }
        });
        Paired { view: view.clone(), row, chip, battery, others: [unpair, switch_to] }
    }

    fn set(&self, busy: bool) {
        let v = &self.view;
        self.row.set_title(&v.name);
        self.row.light(v.active);
        self.row.set_subtitle(&v.line);
        self.battery.set_visible(v.battery.is_some());
        if let Some((pct, live)) = &v.battery {
            self.battery.set_text(pct);
            self.battery.set_tooltip_text(Some(if *live { "Battery" } else { "Battery when it was last connected" }));
        }
        self.chip.root.set_visible(v.active);
        // How it is connected says the line under the name.
        self.chip.set("In use", if v.dot == Dot::Live { Health::Ok } else { Health::Unknown });
        for b in &self.others {
            b.set_visible(!v.active);
            b.set_sensitive(!busy);
        }
    }
}

/// Keeps the paired phones, the one in use first, as the first rows of `list` (Settings).
pub fn setting_rows(ctx: &Ctx, list: &gtk::ListBox) {
    let rows: RefCell<Vec<Paired>> = RefCell::default();
    let (c, weak) = (ctx.clone(), list.downgrade());
    let render = Rc::new(move |d: &StateData| {
        let Some(list) = weak.upgrade() else { return };
        let mut next = row_views(d);
        next.sort_by_key(|v| !v.active);
        let mut rows = rows.borrow_mut();
        if rows.len() != next.len() || rows.iter().zip(&next).any(|(r, v)| r.view.peer != v.peer) {
            for r in rows.drain(..) {
                list.remove(&r.row.row);
            }
            for (i, v) in next.iter().enumerate() {
                let r = Paired::new(&c, v);
                if i == 0 {
                    r.row.row.set_widget_name("phone");
                }
                list.insert(&r.row.row, i as i32);
                rows.push(r);
            }
        }
        let busy = d.pairing != PairingActivity::Idle;
        for (r, v) in rows.iter_mut().zip(next) {
            r.view = v;
            r.set(busy);
        }
    });
    let (c, r) = (ctx.clone(), Rc::clone(&render));
    list.connect_map(move |_| {
        // Someone is looking: "Last seen …" may be old, and ask who is really still nearby.
        c.state.with(|d| r(d));
        if !demo::enabled() {
            session::recheck_phones();
        }
    });
    ctx.state.listen(move |d, ch| {
        if ch.contains(Changes::PHONES | Changes::PAIRING | Changes::SESSION | Changes::LATENCY | Changes::USB | Changes::TELEMETRY) {
            render(d);
        }
    });
}

/// The list on its own, for a panel (Settings in the other look).
pub fn list(ctx: &Ctx) -> gtk::Widget {
    List::new(ctx, false, || {}).root.clone().upcast()
}

/// The switcher as a popover, without a parent: the phone pill places it
/// ([`Ctx::set_phone_switcher`]). It keeps itself up to date while it is open.
pub fn popover(ctx: &Ctx) -> gtk::Popover {
    let pop = plain_popover();
    let weak = pop.downgrade();
    let list = List::new(ctx, true, move || {
        if let Some(p) = weak.upgrade() {
            p.popdown();
        }
    });
    list.root.set_size_request(WIDTH, -1);
    pop.set_child(Some(&list.root));
    pop.update_property(&[gtk::accessible::Property::Label("Phones")]);
    pop
}

/// The switcher as a dialog, from the command bar and other places without an anchor.
pub fn present(ctx: &Ctx) {
    let dialog = adw::Dialog::new();
    dialog.set_title("Phones");
    dialog.set_content_width(WIDTH + 2 * space::L);
    dialog.add_css_class(if mac::enabled() { "mac-dialog" } else { "cg-phones-dialog" });
    let toolbar = adw::ToolbarView::new();
    toolbar.set_top_bar_style(adw::ToolbarStyle::Flat);
    toolbar.add_top_bar(&adw::HeaderBar::new());
    let weak = dialog.downgrade();
    let list = List::new(ctx, true, move || {
        if let Some(d) = weak.upgrade() {
            d.close();
        }
    });
    list.root.set_margin_start(space::M);
    list.root.set_margin_end(space::M);
    list.root.set_margin_bottom(space::L);
    toolbar.set_content(Some(&list.root));
    dialog.set_child(Some(&toolbar));
    dialog.present(ctx.front_window().as_ref());
}

// ---------------------------------------------------------------------------------------------
// Command bar
// ---------------------------------------------------------------------------------------------

/// One "Switch to …" per other phone, kept in step with the list, and the switcher itself.
pub fn register_commands(ctx: &Ctx, bar: &Rc<CommandBar>) {
    let c = ctx.clone();
    bar.add_command(sym::DEVICES, "Phones", "Switch, rename or unpair", "phone switch change other device rename unpair add", move || {
        present(&c)
    });
    let listed: RefCell<Vec<(String, String)>> = RefCell::default();
    let (weak, ctx2) = (Rc::downgrade(bar), ctx.clone());
    ctx.state.listen(move |d, ch| {
        if !ch.contains(Changes::PHONES | Changes::PAIRING) {
            return;
        }
        let Some(bar) = weak.upgrade() else { return };
        let next: Vec<(String, String)> = d.other_phones().map(|p| (p.peer_id.clone(), p.name.clone())).collect();
        let mut listed = listed.borrow_mut();
        if *listed == next {
            return;
        }
        for (_, name) in listed.iter() {
            bar.remove_command(&command_title(name));
        }
        for (peer, name) in &next {
            let (c, peer) = (ctx2.clone(), peer.clone());
            bar.add_command(sym::PHONE, &command_title(name), "Make it the active phone", "switch phone change device", move || {
                switch(&c, &peer)
            });
        }
        *listed = next;
    });
}

fn command_title(name: &str) -> String {
    format!("Switch to {name}")
}

// ---------------------------------------------------------------------------------------------
// Local styles
// ---------------------------------------------------------------------------------------------

const CSS: &str = r#"
popover.cg-phones > contents {
  padding: 6px;
  border-radius: 20px;
  background-color: @cg_float;
  color: @cg_ink;
  border: none;
  box-shadow: inset 0 1px @cg_rim, inset 0 -1px @cg_shade, 0 18px 40px -10px @cg_lens_shadow, 0 1px 2px @cg_lens_shadow;
}
button.cg-ph-main {
  min-height: 58px;
  padding: 0 10px 0 10px;
  border-radius: 14px;
  background: none;
  border: none;
  box-shadow: none;
  font-weight: 400;
  transition: background-color 120ms ease-out;
}
button.cg-ph-main:hover { background-color: alpha(@cg_ink, 0.06); }
button.cg-ph-main:active { background-color: alpha(@cg_ink, 0.10); }
.cg-ph-battery { color: @cg_ink_body; }
.cg-ph-battery.cg-stale { opacity: 0.55; }
.cg-ph-dot { min-width: 7px; min-height: 7px; border-radius: 999px; background-color: transparent; box-shadow: inset 0 0 0 1.5px @cg_ink_faint; }
.cg-ph-dot.cg-here { background-color: @cg_ink_muted; box-shadow: none; }
.cg-ph-dot.cg-live { background-color: @cg_lens_accent; box-shadow: none; }
menubutton.cg-ph-more > button.toggle {
  min-width: 38px; min-height: 44px; padding: 0;
  border-radius: 14px;
  background: none; border: none; box-shadow: none;
  color: @cg_ink_faint;
  transition: background-color 120ms ease-out, color 120ms ease-out;
}
menubutton.cg-ph-more > button.toggle:hover, menubutton.cg-ph-more > button.toggle:checked { background-color: alpha(@cg_ink, 0.08); color: @cg_ink_strong; }
button.cg-ph-menu {
  min-height: 32px;
  padding: 6px 14px;
  border-radius: 14px;
  background: none; border: none; box-shadow: none;
  color: @cg_ink_body;
  font-weight: 500;
  transition: background-color 120ms ease-out;
}
button.cg-ph-menu:hover { background-color: alpha(@cg_ink, 0.06); }
button.cg-ph-menu.cg-danger, button.cg-ph-menu.cg-danger .cg-ph-menu-title { color: @cg_error; }
.cg-ph-menu-title { color: @cg_ink_strong; }
.cg-ph-rule { min-height: 1px; margin: 6px 12px; background-color: alpha(@cg_ink, 0.09); }
button.cg-ph-main:focus-visible, button.cg-ph-menu:focus-visible, menubutton.cg-ph-more > button.toggle:focus-visible {
  outline: 2px solid @cg_lens_accent; outline-offset: -2px;
}
dialog.cg-phones-dialog headerbar { background: none; box-shadow: none; }
dialog.cg-phones-dialog toolbarview { background: @cg_float; }
"#;

fn install_css() {
    if mac::enabled() {
        return crate::ui::mac::style::install();
    }
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PairedSummary;
    use conduit_ffi::{ConnState, ConnectionProblem};

    fn two() -> StateData {
        let phone = |id: &str, name: &str| PhoneInfo { peer_id: id.into(), name: name.into(), ..Default::default() };
        StateData {
            paired: Some(Some(PairedSummary { peer_id: "a".into(), name: "V2437".into(), last_lan_host: None })),
            phones: vec![phone("a", "Mine"), PhoneInfo { battery: Some((61, false)), nearby: true, ..phone("b", "Work") }],
            client_alive: true,
            ..Default::default()
        }
    }

    #[test]
    fn rows_never_show_an_old_battery_as_live() {
        let mut d = two();
        d.session.state = ConnState::Active;
        d.phones[0].battery = Some((82, false));
        let mine = row_view(&d, &d.phones[0], 0);
        assert_eq!((mine.battery, mine.dot, mine.active), (Some(("82%".into(), true)), Dot::Live, true));
        let work = row_view(&d, &d.phones[1], 0);
        assert_eq!((work.battery, work.dot, work.line.as_str()), (Some(("61%".into(), false)), Dot::Here, "Nearby"));
        d.telemetry_stale = true;
        assert_eq!(row_view(&d, &d.phones[0], 0).battery, Some(("82%".into(), false)));
    }

    #[test]
    fn the_phone_in_use_says_how_it_is_connected_and_its_details_stand_below() {
        let mut d = two();
        let line = |d: &StateData| row_view(d, &d.phones[0], 7_200_000).line;
        d.phones[0].last_seen_ms = Some(0);
        d.session.state = ConnState::Connecting;
        assert_eq!(line(&d), "Looking…");
        d.session.state = ConnState::Disconnected;
        assert_eq!((line(&d).as_str(), facts(&d)), ("Not connected · last seen 2 h ago", None));
        d.session.state = ConnState::Active;
        d.session.route = conduit_ffi::ActiveRoute::Usb;
        d.latency_ms = Some(3);
        assert_eq!((line(&d).as_str(), facts(&d).as_deref()), ("Connected by cable", Some("3 ms delay")));
        let mut t = crate::state::empty_telemetry();
        t.battery.temp_tenths_c = 312;
        d.telemetry = Some(t);
        assert_eq!(facts(&d).as_deref(), Some("3 ms delay · 31 °C"));
        d.telemetry_stale = true;
        assert_eq!(facts(&d).as_deref(), Some("3 ms delay"));
    }

    #[test]
    fn the_nth_phone_is_the_one_in_the_list() {
        let d = two();
        assert_eq!(nth(&d, 1), Ok(None), "already active");
        assert_eq!(nth(&d, 2), Ok(Some("b".to_owned())));
        assert_eq!(nth(&d, 3), Err("There is no phone 3: 2 are paired".to_owned()));
        assert!(nth(&d, 0).is_err());
        assert_eq!(nth(&StateData::default(), 1), Err("No phone is paired yet".to_owned()));
    }

    #[test]
    fn connect_is_offered_only_when_nothing_is_running() {
        let mut d = two();
        d.session.state = ConnState::Connecting;
        assert!(!link_stopped(&d));
        d.session.state = ConnState::Disconnected;
        assert!(link_stopped(&d));
        d.session.state = ConnState::Active;
        d.client_alive = false;
        assert!(link_stopped(&d));
    }

    #[test]
    fn a_refused_key_asks_for_pairing_again() {
        let mut d = two();
        d.session.state = ConnState::Connecting;
        d.session.problem = Some(ConnectionProblem::AuthRejected);
        let v = row_view(&d, &d.phones[0], 0);
        assert!(v.rejected);
        assert_eq!(v.line, "Needs pairing again");
        assert!(!row_view(&d, &d.phones[1], 0).rejected);
    }

    #[test]
    fn the_tray_lists_the_other_phones() {
        let mut d = two();
        assert_eq!(tray_entries(&d), vec![("b".to_owned(), "Work · Nearby".to_owned())]);
        d.phones[1].nearby = false;
        assert_eq!(tray_entries(&d)[0].1, "Work");
        d.phones.pop();
        assert!(tray_entries(&d).is_empty());
    }

    /// Design QA: the switcher in its states, as `$CONDUIT_SNAPSHOT_DIR/phones-*.png`. Needs a
    /// display (Broadway works) and a throwaway HOME; run with
    /// `cargo test -p conduit-gtk phones_snapshots -- --ignored --test-threads=1`.
    #[test]
    #[ignore = "renders PNGs; needs a display and CONDUIT_SNAPSHOT_DIR"]
    fn phones_snapshots() {
        use crate::design::snapshot;
        let Some(dir) = snapshot::dir() else { return };
        gtk::init().expect("gtk init");
        adw::init().expect("adw init");
        snapshot::freeze_motion();
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        crate::design::install_standalone(crate::theme::roles::MonetPreset::PixelBlue);
        std::fs::create_dir_all(&dir).expect("snapshot dir");
        let frame = gtk::CssProvider::new();
        frame.load_from_string(&CSS.replace("popover.cg-phones > contents", ".cg-phones-frame"));
        if let Some(d) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &frame, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 4);
        }
        let app = adw::Application::new(None, gtk::gio::ApplicationFlags::NON_UNIQUE);
        let hub = crate::client::ClientHub::new().expect("hub");
        let settings: Rc<RefCell<conduit_platform::settings::Settings>> = Rc::default();
        let toasts = crate::toasts::Toasts::new(&app, Rc::clone(&hub), Rc::clone(&settings));
        let ctx = Ctx::new(&app, hub, crate::state::AppState::new(), settings, toasts);
        let now = crate::features::policy::now_ms();
        let live = |d: &mut StateData| {
            *d = two();
            d.phones[0].battery = Some((82, false));
            d.phones.push(PhoneInfo {
                peer_id: "c".into(),
                name: "An old phone with quite a long name".into(),
                last_seen_ms: Some(now - 3 * 86_400_000),
                ..Default::default()
            });
            d.session.state = ConnState::Active;
            d.session.route = conduit_ffi::ActiveRoute::Usb;
            d.latency_ms = Some(3);
        };
        type Setup<'a> = &'a dyn Fn(&mut StateData);
        let states: [(&str, Setup); 5] = [
            ("live", &live),
            ("single", &|d| {
                live(d);
                d.phones.truncate(1);
            }),
            ("reconnecting", &|d| {
                live(d);
                d.session.state = ConnState::Reconnecting;
                d.had_session = true;
            }),
            ("two-cables", &|d| {
                live(d);
                d.session.state = ConnState::Connecting;
                d.usb_cable = conduit_ffi::UsbCable::Several(2);
            }),
            ("refused", &|d| {
                live(d);
                d.session.state = ConnState::Reconnecting;
                d.session.problem = Some(ConnectionProblem::AuthRejected);
            }),
        ];
        let pump = |ms: u64| {
            let main = glib::MainContext::default();
            let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
            while std::time::Instant::now() < end {
                while main.iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
        };
        for (name, setup) in states {
            let mut next = StateData::default();
            setup(&mut next);
            ctx.state.update(Changes::ALL, move |d| *d = next);
            let win = adw::Window::new();
            crate::design::style_window(&win);
            let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
            holder.add_css_class("cg-phones-frame");
            holder.set_halign(gtk::Align::Center);
            holder.set_valign(gtk::Align::Center);
            let list = List::new(&ctx, true, || {});
            list.root.set_size_request(WIDTH, -1);
            holder.append(&list.root);
            win.set_content(Some(&crate::design::AmbientLayer::wrap(&holder)));
            win.set_size_request(460, 420);
            win.set_default_size(460, 420);
            win.present();
            pump(2500);
            if let Err(e) = snapshot::save(&win, &dir.join(format!("phones-{name}.png")), None) {
                eprintln!("snapshot {name}: {e}");
            }
            win.destroy();
            pump(100);
        }
    }

    #[test]
    fn local_css_has_balanced_braces() {
        assert_eq!(CSS.matches('{').count(), CSS.matches('}').count());
    }

    #[test]
    fn a_switch_names_what_it_ends() {
        assert!(what_ends(false, false, false, false).is_empty());
        assert_eq!(listed(&what_ends(true, false, false, false)), "PC Mode");
        assert_eq!(listed(&what_ends(false, true, true, false)), "the recording and the phone's windows");
        assert_eq!(listed(&what_ends(true, true, false, true)), "PC Mode, the recording, and the file transfer");
    }
}
