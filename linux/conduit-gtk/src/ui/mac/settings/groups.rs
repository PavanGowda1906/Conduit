//! The groups after the first one: which rows they have, in which order, under which heads.

use super::{Group, Room};
use crate::design::demo;
use crate::design::mac::{self, ic, AppTile, List, Plate, Row, Section, Segmented};
use crate::design::widgets::set_accessible_label;
use crate::features::mount::MountStatus;
use crate::session;
use crate::state::{Changes, PairingActivity, StateData};
use crate::ui::settings::{self as shared, Capability, Health, SettingRow, StatusChip};
use crate::ui::{pairing, Ctx, Section as Goto};
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) fn build(ctx: &Ctx, g: Group, room: &Rc<Room>) -> gtk::Box {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 20);
    match g {
        // Built by `look.rs`.
        Group::Look => {}
        Group::Connection => connection(ctx, &col, room),
        Group::Mirror => mirror(ctx, &col, room),
        Group::PcMode => pc_mode(ctx, &col, room),
        Group::Notifications => notifications(ctx, &col),
        Group::Clipboard => clipboard(ctx, &col),
        Group::Files => files(ctx, &col),
        Group::Shortcuts => shortcuts(&col),
        Group::General => general(ctx, &col),
        Group::About => about(&col),
    }
    col
}

// ---- Pieces ------------------------------------------------------------------------------------------

/// A section at the end of `col` that the search finds as `id`.
fn part(col: &gtk::Box, id: &str, title: &str) -> Section {
    let s = mac::section(title);
    s.root.set_widget_name(id);
    col.append(&s.root);
    s
}

/// A quiet line under a list.
fn note(s: &str) -> gtk::Label {
    let l = mac::wrapped(mac::small(s));
    l.set_margin_start(4);
    l.set_margin_end(4);
    l
}

/// A row with a value that can be long, at the right.
fn fact(list: &gtk::ListBox, title: &str) -> gtk::Label {
    let v = mac::wrapped(mac::small(""));
    v.set_xalign(1.0);
    v.set_justify(gtk::Justification::Right);
    v.set_natural_wrap_mode(gtk::NaturalWrapMode::None);
    v.set_max_width_chars(64);
    let r = Row::new(title).trailing(&v);
    r.title.set_ellipsize(gtk::pango::EllipsizeMode::None);
    list.append(&r.root);
    v
}

/// Lets the wide menus of a list go under their words.
fn flex(list: &gtk::ListBox, room: &Room) {
    let mut i = 0;
    while let Some(r) = list.row_at_index(i) {
        if let Some(line) = r.child().and_downcast::<gtk::Box>() {
            if has_menu(line.upcast_ref()) {
                room.add(&line);
            }
        }
        i += 1;
    }
}

fn has_menu(w: &gtk::Widget) -> bool {
    if w.is::<gtk::DropDown>() {
        return true;
    }
    let mut c = w.first_child();
    while let Some(k) = c {
        if has_menu(&k) {
            return true;
        }
        c = k.next_sibling();
    }
    false
}

/// What this computer has or lacks for a page, as rows; the fix is the second line.
fn needs(ctx: &Ctx, list: &gtk::ListBox, which: &'static [&'static str]) {
    let shown: RefCell<Vec<Capability>> = RefCell::default();
    let rows: RefCell<Vec<gtk::ListBoxRow>> = RefCell::default();
    let weak = list.downgrade();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        let Some(list) = weak.upgrade().filter(|_| ch.contains(Changes::CAPS)) else { return };
        let Some(caps) = &d.caps else { return };
        let now: Vec<Capability> = shared::capabilities(caps).into_iter().filter(|c| which.contains(&c.chip)).collect();
        if *shown.borrow() == now {
            return;
        }
        for r in rows.take() {
            list.remove(&r);
        }
        for c in &now {
            let r = SettingRow::new(None, c.title, &c.detail);
            let s = StatusChip::new();
            s.set(if c.ok { "Ready" } else { "Missing" }, if c.ok { Health::Ok } else { Health::Attention });
            r.set_trailing(&s.root);
            list.append(&r.row);
            rows.borrow_mut().push(r.row);
        }
        shown.replace(now);
    });
}

// ---- Connection and phones ---------------------------------------------------------------------------

fn connection(ctx: &Ctx, col: &gtk::Box, room: &Rc<Room>) {
    // ---- Phones ----
    let phones = part(col, "phone", "Your phones");
    phones.set_link("Pair with a code");
    let c = ctx.clone();
    phones.link.connect_clicked(move |_| pairing::present_code(&c));
    let paired = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let card = mac::card_padded(0);
    card.add_css_class("ms-phones");
    card.set_overflow(gtk::Overflow::Hidden);
    card.append(&crate::ui::phones::list(ctx));
    paired.append(&card);
    let auto = shared::switch_list();
    auto.append(&{
        let on = ctx.settings.borrow().auto_switch_phone;
        shared::switch_row(
            ctx,
            "auto_switch_phone",
            "",
            "Switch automatically",
            "When this phone is gone and another one is nearby",
            on,
            |s, v| s.auto_switch_phone = v,
            |_, _| {},
        )
    });
    paired.append(&auto);
    let state = note("");
    paired.append(&state);
    phones.add(&paired);
    let first = crate::ui::first_steps::build(ctx);
    phones.add(&first);
    phones.add(&crate::ui::phone_ready::build(ctx, 0));

    // ---- How ----
    let how = part(col, "connection", "Connection");
    let list = List::new();
    let now = ctx.state.with(|d| d.transport_mode);
    let index = |m| shared::MODES.iter().position(|x| *x == m).unwrap_or(0);
    let modes = Segmented::new(&shared::MODE_LABELS, index(now));
    // Its words are never cut off.
    modes.root.set_size_request(262, -1);
    let mode = Row::new("Connection mode").subtitle(shared::mode_note(now)).wrap().trailing(&modes.root);
    room.add(&mode.line);
    list.add(&mode);
    let route = fact(&list.root, "Now");
    let phone = fact(&list.root, "Phone");
    let wifi = fact(&list.root, "Phone Wi-Fi");
    how.add(&list.root);
    let facts = part(col, "link_facts", "Encryption");
    let list = List::new();
    let keys = fact(&list.root, "Session keys");
    keys.set_text("New for every connection (P-256, forward secrecy)");
    let storage = fact(&list.root, "Pairing key");
    facts.add(&list.root);
    let c = ctx.clone();
    let sub = mode.subtitle.clone();
    modes.connect_changed(move |i| {
        if let Some(m) = shared::MODES.get(i).copied() {
            sub.set_text(shared::mode_note(m));
            if c.state.with(|d| d.transport_mode) != m {
                session::set_transport_mode(&c, m);
            }
        }
    });

    let (sample, link) = (demo::enabled(), phones.link.clone());
    let modes = Rc::downgrade(&modes);
    let sub = mode.subtitle.clone();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::PAIRING | Changes::SESSION | Changes::PHONE_INFO | Changes::LATENCY | Changes::PHONES) {
            return;
        }
        if let Some(m) = modes.upgrade() {
            m.select(index(d.transport_mode));
        }
        sub.set_text(shared::mode_note(d.transport_mode));
        let v = if sample { shared::demo_hero_view() } else { shared::hero_view(d) };
        paired.set_visible(v.paired);
        first.set_visible(!v.paired);
        link.set_visible(v.paired);
        link.set_sensitive(d.pairing == PairingActivity::Idle);
        auto.set_visible(sample || d.phones.len() > 1);
        state.set_text(&v.lead);
        route.set_text(&v.route);
        wifi.set_text(&v.wifi);
        phone.set_text(&if sample { format!("{} (sample)", demo::MAC_PHONE) } else { shared::phone_line(d) });
        storage.set_text(shared::key_storage_line(d.secret_location));
    });

    // ---- Permissions ----
    let p = part(col, "permissions", "Phone permissions");
    p.set_link("Check again");
    let meta = mac::small("");
    if let Some(head) = p.title.parent().and_downcast::<gtk::Box>() {
        p.title.set_ellipsize(gtk::pango::EllipsizeMode::None);
        meta.set_ellipsize(gtk::pango::EllipsizeMode::End);
        head.insert_child_after(&meta, Some(&p.title));
    }
    let list = List::new();
    let c = ctx.clone();
    p.link.connect_clicked(move |_| session::refresh_phone_info(&c));
    shared::permission_rows(ctx, &list.root, &meta, &p.link);
    p.add(&list.root);
    p.add(&note(
        "As the phone reports them. Android may call Notification access a restricted setting: Conduit \u{203a} Setup on \
         the phone says how to allow it. Fix by cable runs one adb command on the paired phone only.",
    ));

    // ---- Control ----
    let p = part(col, "remote", "Control from the phone");
    let list = shared::switch_list();
    let service = Rc::clone(&crate::features::start(ctx).remote_pc);
    list.append(&crate::features::remote_pc::remote_pc_row(ctx, &service));
    p.add(&list);
    p.add(&note(
        "Off by default. Input arrives only over the encrypted link from the paired phone; no port is opened. Turning it off \
         removes the virtual input devices at once.",
    ));

    // ---- Wireless scrcpy ----
    let p = part(col, "wireless", "Screen over Wi-Fi");
    let list = shared::switch_list();
    let error = mac::wrapped(crate::design::widgets::text("", &["ms-bad"]));
    let arm = mac::button("Turn on", None, mac::Kind::Normal);
    let disarm = mac::button("Pause", None, mac::Kind::Normal);
    shared::wireless_rows(ctx, &list, error.clone(), arm.clone(), disarm.clone());
    p.add(&list);
    let foot = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    foot.set_margin_start(4);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 4);
    words.set_hexpand(true);
    words.append(&error);
    words.append(&mac::wrapped(mac::small(
        "Mirror, PC Mode, App windows and Camera over encrypted Wi-Fi through Conduit's own bridge. adb listens on port \
         5555, shared with Shizuku.",
    )));
    foot.append(&words);
    foot.append(&arm);
    foot.append(&disarm);
    p.add(&foot);

    // ---- Firewall ----
    let p = part(col, "firewall", "Firewall");
    let list = List::new();
    let row = SettingRow::new(None, "Checking the host firewall…", "");
    let status = StatusChip::new();
    row.set_trailing(&status.root);
    list.root.append(&row.row);
    let copy = mac::button("Copy", None, mac::Kind::Normal);
    set_accessible_label(&copy, "Copy the firewall command", false);
    let line = Row::new("").wrap().trailing(&copy);
    line.title.remove_css_class("mac-text");
    line.title.add_css_class("mac-mono");
    line.title.set_selectable(true);
    line.root.set_visible(false);
    list.add(&line);
    p.add(&list.root);
    let command: Rc<RefCell<Option<String>>> = Rc::default();
    let (c, cmd) = (ctx.clone(), Rc::clone(&command));
    copy.connect_clicked(move |_| {
        if let Some(s) = cmd.borrow().as_deref() {
            crate::toasts::copy_text(s);
            c.toast("Command copied");
        }
    });
    ctx.hub.spawn(conduit_platform::firewall::detect(), move |fw| {
        let (t, sub, cmd) = shared::firewall_view(fw);
        row.set_title(&t);
        row.set_subtitle(&sub);
        let bad = cmd.is_some();
        status.set(if bad { "Blocks pairing" } else { "OK" }, if bad { Health::Attention } else { Health::Ok });
        line.set_title(cmd.as_deref().unwrap_or(""));
        line.root.set_visible(bad);
        command.replace(cmd);
    });
}

// ---- Mirror, camera, PC Mode ----------------------------------------------------------------------------

fn mirror(ctx: &Ctx, col: &gtk::Box, room: &Rc<Room>) {
    let s = ctx.settings.borrow().clone();
    let p = part(col, "mirroring", "Picture");
    let list = shared::switch_list();
    let says = note("");
    shared::mirror_rows(ctx, &list, says.clone());
    flex(&list, room);
    p.add(&list);
    p.add(&says);

    let p = part(col, "", "While you mirror");
    let list = shared::switch_list();
    list.append(&shared::mirror_part::when_app_opens_row(ctx));
    list.append(&shared::mirror_part::broken_screen_row(ctx));
    list.append(&shared::stay_awake_row(ctx, s.stay_awake));
    list.append(&shared::screen_off_row(ctx, s.turn_screen_off));
    p.add(&list);

    let p = part(col, "", "Camera");
    let list = shared::switch_list();
    list.append(&shared::mirror_part::stream_numbers_row(ctx));
    shared::camera_rows(ctx, &list);
    flex(&list, room);
    p.add(&list);

    let p = part(col, "", "Needed on this computer");
    let list = List::new();
    needs(ctx, &list.root, &["scrcpy", "adb"]);
    p.add(&list.root);
}

fn pc_mode(ctx: &Ctx, col: &gtk::Box, room: &Rc<Room>) {
    let offer = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    offer.add_css_class("mac-notice");
    let words = mac::wrapped(mac::value(""));
    words.set_hexpand(true);
    let fix = mac::button("Match screen", None, mac::Kind::Normal);
    offer.append(&words);
    offer.append(&fix);
    col.append(&offer);
    let desk = part(col, "pcmode", "Desktop");
    let more = part(col, "", "Sound, apps and mouse");
    let (list, second) = (shared::switch_list(), shared::switch_list());
    desk.add(&list);
    more.add(&second);
    let says = note("");
    more.add(&says);
    let offer = shared::PcOffer { root: offer.upcast(), text: words, button: fix };
    shared::pc_mode_rows(ctx, &list, &second, offer, says);
    flex(&list, room);
    flex(&second, room);
}

// ---- Notifications, clipboard, files ----------------------------------------------------------------------

fn notifications(ctx: &Ctx, col: &gtk::Box) {
    let s = ctx.settings.borrow().clone();
    let p = part(col, "alerts", "On this computer");
    let list = shared::switch_list();
    list.append(&shared::floating_row(ctx, s.floating_alerts));
    let calls = crate::features::calls::call_alerts_row(ctx);
    calls.set_widget_name("calls");
    list.append(&calls);
    shared::call_sound_rows(ctx, &list);
    list.append(&shared::screenshot_row(ctx, s.screenshot_popups));
    needs(ctx, &list, &["Notifications"]);
    p.add(&list);

    let p = part(col, "", "Privacy");
    let list = shared::switch_list();
    list.append(&shared::sensitive_row(ctx, s.hide_sensitive_apps));
    p.add(&list);
    p.add(&note("Notification text and codes are shown here and never written to logs or disk."));

    let p = part(col, "", "Apps and access");
    let list = List::new();
    let c = ctx.clone();
    let muted = Row::new("Muted apps")
        .subtitle("Listed on the Notifications page, but they don't pop up")
        .wrap()
        .chevron()
        .on_activate(move || c.navigate(Goto::Alerts));
    muted.root.set_widget_name("muted_apps");
    list.add(&muted);
    let c = ctx.clone();
    let access = Row::new("Notification access on the phone").chevron().on_activate(move || super::show(&c, "permissions"));
    list.add(&access);
    p.add(&list.root);
    let c = ctx.clone();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if ch.contains(Changes::SETTINGS) {
            let n = crate::features::notifications::muted_apps(&c.settings.borrow().extra).len();
            muted.set_detail(&if n == 0 { "None".to_owned() } else { n.to_string() });
        }
        if ch.contains(Changes::PHONE_INFO | Changes::SESSION) {
            let v = d.permissions.as_ref().map(|p| p.notification_listener_granted);
            access.set_detail(shared::status_word(if demo::enabled() { Some(true) } else { v }));
        }
    });
}

fn clipboard(ctx: &Ctx, col: &gtk::Box) {
    let s = ctx.settings.borrow().clone();
    let p = part(col, "", "Sync");
    let list = shared::switch_list();
    list.append(&shared::autosync_row(ctx, s.clipboard_autosync));
    list.append(&shared::copy_screenshots_row(ctx, s.auto_copy_screenshots));
    list.append(&shared::save_pictures_row(ctx, s.save_new_pictures));
    p.add(&list);
    p.add(&note("What you copy goes only to your paired phone, encrypted, and is never written to logs or disk."));
    let p = part(col, "", "Needed on this computer");
    let list = List::new();
    needs(ctx, &list.root, &["Clipboard"]);
    p.add(&list.root);
}

fn files(ctx: &Ctx, col: &gtk::Box) {
    let p = part(col, "mount", "In your file manager");
    p.set_link("Open Files");
    let c = ctx.clone();
    p.link.connect_clicked(move |_| c.navigate(Goto::Files));
    let list = List::new();
    let row = SettingRow::new(None, "Phone in your file manager", "");
    let button = mac::button("Show in Files", None, mac::Kind::Normal);
    row.set_trailing(&button);
    list.root.append(&row.row);
    needs(ctx, &list.root, &["Files mount"]);
    p.add(&list.root);

    let mount = Rc::clone(&crate::features::start(ctx).mount);
    let m = Rc::downgrade(&mount);
    button.connect_clicked(move |_| {
        if let Some(m) = m.upgrade() {
            match m.status() {
                MountStatus::Unmounted => m.mount(),
                MountStatus::Mounted(_) => m.unmount_by_user(),
                MountStatus::Mounting | MountStatus::Unmounting => {}
            }
        }
    });
    let (m, c, b) = (Rc::downgrade(&mount), ctx.clone(), button.downgrade());
    let render: Rc<dyn Fn()> = Rc::new(move || {
        let (Some(m), Some(b)) = (m.upgrade(), b.upgrade()) else { return };
        let (live, fuse) = c.state.with(|d| (d.is_active(), d.caps.as_ref().is_none_or(|c| c.fuse)));
        let at = m.mountpoint().map(|p| p.display().to_string());
        let (label, says, on) = mount_view(&m.status(), at.as_deref(), m.error().as_deref(), live, fuse);
        row.set_subtitle(&says);
        mac::set_button(&b, label, None);
        b.set_sensitive(on);
    });
    let r = Rc::clone(&render);
    mount.changed.add(move || r());
    ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::SESSION | Changes::CAPS) {
            render();
        }
    });

    let p = part(col, "", "Access");
    let list = List::new();
    let c = ctx.clone();
    let access = Row::new("All files access on the phone")
        .subtitle("Browse, upload and mount shared storage")
        .wrap()
        .chevron()
        .on_activate(move || super::show(&c, "permissions"));
    list.add(&access);
    p.add(&list.root);
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if ch.contains(Changes::PHONE_INFO | Changes::SESSION) {
            let v = d.permissions.as_ref().map(|p| p.all_files_access);
            access.set_detail(shared::status_word(if demo::enabled() { Some(true) } else { v }));
        }
    });
}

/// The mount's button, the line that explains it, and whether the button works.
fn mount_view(s: &MountStatus, at: Option<&str>, error: Option<&str>, live: bool, fuse: bool) -> (&'static str, String, bool) {
    let label = match s {
        MountStatus::Unmounted => "Show in Files",
        MountStatus::Mounting => "Opening…",
        MountStatus::Mounted(_) => "Hide from Files",
        MountStatus::Unmounting => "Hiding…",
    };
    let says = match (s, at) {
        (MountStatus::Mounted(_), Some(at)) => format!("In the folder {at}"),
        _ if error.is_some() => format!("Not shown: {}", error.unwrap_or_default()),
        _ if !fuse => "Install the package fuse3 first.".to_owned(),
        _ if !live => "Connect the phone first.".to_owned(),
        _ => "Use the phone's storage from any app on this computer.".to_owned(),
    };
    let on = match s {
        MountStatus::Unmounted => live && fuse,
        MountStatus::Mounted(_) => true,
        MountStatus::Mounting | MountStatus::Unmounting => false,
    };
    (label, says, on)
}

// ---- Shortcuts, general, about --------------------------------------------------------------------------------

fn shortcuts(col: &gtk::Box) {
    match crate::shortcuts::coordinator() {
        Some(c) => {
            let w = crate::shortcuts::editor::panel_widget(&c);
            w.set_widget_name("keyboard");
            col.append(&w);
        }
        None => col.append(&mac::empty(
            ic::KEYBOARD,
            "Shortcuts could not be loaded",
            "They can't be edited in this session. Restart Conduit to try again.",
            None,
        )),
    }
}

fn general(ctx: &Ctx, col: &gtk::Box) {
    let p = part(col, "startup", "Startup");
    let list = shared::switch_list();
    shared::startup_rows(ctx, &list);
    p.add(&list);

    let p = part(col, "computer", "This computer");
    let list = List::new();
    needs(ctx, &list.root, &["Notifications", "Tray", "Keyring", "Files mount", "Webcam", "scrcpy", "adb", "Clipboard"]);
    p.add(&list.root);
    let says = note("Checking this computer…");
    p.add(&says);
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if let Some(c) = d.caps.as_ref().filter(|_| ch.contains(Changes::CAPS)) {
            let items = shared::capabilities(c);
            says.set_text(&format!("{}. {}", shared::health_summary(&items), shared::session_line(c)));
        }
    });

    let p = part(col, "tools", "Tool paths");
    let card = mac::card_padded(14);
    card.set_spacing(16);
    shared::tool_fields(ctx, &card);
    p.add(&card);
    p.add(&note("Leave a path empty to find the tool on PATH. A new adb path applies to new actions and the next start."));
}

fn about(col: &gtk::Box) {
    let card = mac::card_padded(18);
    card.set_widget_name("about");
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let has = gtk::gdk::Display::default()
        .is_some_and(|d| gtk::IconTheme::for_display(&d).has_icon(crate::app::APP_ID));
    if has {
        let i = gtk::Image::from_icon_name(crate::app::APP_ID);
        i.set_pixel_size(64);
        line.append(&i);
    } else {
        let t = AppTile::new(64);
        t.set_symbol(ic::PHONE, Plate::Blue);
        line.append(&t);
    }
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    words.set_valign(gtk::Align::Center);
    words.append(&mac::title("Conduit"));
    words.append(&mac::muted(&format!("Version {}", shared::VERSION)));
    line.append(&words);
    card.append(&line);
    col.append(&card);

    let p = part(col, "", "Private by design");
    let list = List::new();
    for (icon, what, how) in [
        (ic::LOCK, "Only your paired phone", "Conduit talks to it over USB or an encrypted, paired Wi-Fi link."),
        (ic::SHIELD, "No account, no server, no telemetry", "Nothing leaves this computer and your phone."),
        (ic::EYE_OFF, "Nothing written down", "Notification text, codes and clipboard contents never go to logs or disk."),
    ] {
        list.add(&Row::new(what).subtitle(how).wrap().icon(icon, mac::Tint::Muted));
    }
    p.add(&list.root);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mount_says_why_it_cannot() {
        let v = |s: &MountStatus, live, fuse| mount_view(s, None, None, live, fuse);
        assert!(v(&MountStatus::Unmounted, true, true).2);
        assert_eq!(v(&MountStatus::Unmounted, false, true), ("Show in Files", "Connect the phone first.".into(), false));
        assert!(v(&MountStatus::Unmounted, true, false).1.contains("fuse3"));
        let on = MountStatus::Mounted("/run/x".into());
        assert_eq!(mount_view(&on, Some("/run/x"), None, false, true), ("Hide from Files", "In the folder /run/x".into(), true));
        assert!(mount_view(&MountStatus::Unmounted, None, Some("busy"), true, true).1.contains("busy"));
    }
}
