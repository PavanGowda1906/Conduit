//! Pictures of the settings, the dialogs, the switcher, search and messages, for looking at them:
//! `CONDUIT_PARTS_DIR=DIR CONDUIT_UI=mac cargo test -p conduit-gtk mac_parts -- --ignored`, on a
//! private display (as `linux/scripts/design-shots.sh` makes one) with a throwaway HOME.

use super::settings;
use crate::design::icon::sym;
use crate::design::snapshot;
use crate::design::widgets::pixel::{Tile, TileGrid};
use crate::state::{AppState, Changes, PairedSummary, PhoneInfo, StateData};
use crate::toasts::{CallCard, CallKind, Toasts};
use crate::ui::{Ctx, Section};
use adw::prelude::*;
use gtk::{gio, glib};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

fn pump(ms: u64) {
    let main = glib::MainContext::default();
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        while main.iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn save(w: &impl IsA<gtk::Widget>, dir: &Path, name: &str) {
    for _ in 0..20 {
        match snapshot::save(w, &dir.join(format!("{name}.png")), None) {
            Ok(()) => return,
            Err(_) => pump(100),
        }
    }
    eprintln!("{name}: not drawn");
}

/// A widget that is a surface of its own in the app, on a plain window.
fn alone(w: &gtk::Widget, frame: &[&str], width: i32, dir: &Path, name: &str) {
    let win = adw::Window::new();
    win.add_css_class("mac-window");
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for c in frame {
        b.add_css_class(c);
    }
    b.set_halign(gtk::Align::Center);
    b.set_valign(gtk::Align::Start);
    b.set_margin_top(24);
    b.set_margin_bottom(24);
    b.append(w);
    win.set_content(Some(&b));
    win.set_size_request(width, 200);
    win.present();
    pump(700);
    save(&win, dir, name);
    b.remove(w);
    win.destroy();
}

fn paired(d: &mut StateData) {
    let phone = |id: &str, name: &str| PhoneInfo { peer_id: id.into(), name: name.into(), ..Default::default() };
    d.paired = Some(Some(PairedSummary { peer_id: "a".into(), name: "My phone".into(), last_lan_host: None }));
    d.phones = vec![phone("a", "My phone"), PhoneInfo { battery: Some((61, false)), nearby: true, ..phone("b", "Work") }];
    d.client_alive = true;
    d.caps = Some(conduit_platform::caps::Capabilities { wayland: true, wl_clipboard: true, notification_daemon: true, ..Default::default() });
}

#[test]
#[ignore = "writes pictures; needs a display, CONDUIT_UI=mac and CONDUIT_PARTS_DIR"]
fn mac_parts() {
    let Some(dir) = std::env::var_os("CONDUIT_PARTS_DIR").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&dir).expect("directory");
    adw::init().expect("display");
    snapshot::freeze_motion();
    let app = adw::Application::new(Some("io.conduit.Parts"), gio::ApplicationFlags::NON_UNIQUE);
    app.register(gio::Cancellable::NONE).expect("app");
    let hub = crate::client::ClientHub::new().expect("hub");
    let store: Rc<std::cell::RefCell<conduit_platform::settings::Settings>> = Rc::default();
    let toasts = Toasts::new(&app, Rc::clone(&hub), Rc::clone(&store));
    let ctx = Ctx::new(&app, hub, AppState::new(), store, toasts);
    let theme = crate::theme::install(&ctx);
    crate::design::install(&ctx);
    crate::shortcuts::install(&ctx);
    let only = std::env::var("CONDUIT_PARTS_ONLY").unwrap_or_default();
    let want = |k: &str| only.is_empty() || only.split(',').any(|o| o == k);
    let win = crate::ui::window::build(&ctx);
    let size = |w: i32, h: i32| {
        win.set_visible(false);
        win.set_size_request(w, h);
        win.set_default_size(w, h);
        win.present();
        pump(500);
    };
    for (scheme, look) in [("dark", crate::theme::store::Appearance::Dark), ("light", crate::theme::store::Appearance::Light)] {
        theme.set_appearance(look);
        for (w, h) in [(1280, 820), (716, 822)] {
            let tag = format!("{w}-{scheme}");
            for state in ["unpaired", "paired"] {
                ctx.state.update(Changes::ALL, move |d| {
                    *d = StateData { paired: Some(None), ..Default::default() };
                    if state == "paired" {
                        paired(d);
                    }
                });
                size(w, h);
                if want("groups") {
                    for g in settings::Group::ALL {
                        if state == "unpaired" && g != settings::Group::Connection {
                            continue;
                        }
                        settings::show(&ctx, g.id());
                        pump(400);
                        save(&win, &dir, &format!("settings-{}-{state}-{tag}", g.id()));
                    }
                }
            }
            if want("tall") {
                size(w, 2100);
                for g in settings::Group::ALL {
                    settings::show(&ctx, g.id());
                    pump(400);
                    save(&win, &dir, &format!("tall-{}-{tag}", g.id()));
                }
                size(w, h);
            }
            if want("found") {
                settings::show(&ctx, "hide_sensitive_apps");
                pump(500);
                save(&win, &dir, &format!("found-{tag}"));
            }
            ctx.navigate(Section::Settings);
            if want("dialogs") {
                for (name, d) in crate::ui::pairing::sample_dialogs() {
                    d.present(Some(&win));
                    // Broadway lays the sheet out only with a new surface.
                    size(w, h);
                    save(&win, &dir, &format!("pair-{name}-{tag}"));
                    d.force_close();
                    pump(150);
                }
                crate::ui::pairing::confirm_unpair(&ctx, "a");
                size(w, h);
                save(&win, &dir, &format!("ask-unpair-{tag}"));
                close_dialog(&win);
                crate::ui::phones::present(&ctx);
                size(w, h);
                save(&win, &dir, &format!("phones-dialog-{tag}"));
                close_dialog(&win);
            }
            if want("search") {
                let _ = WidgetExt::activate_action(&win, "win.open-commands", None);
                pump(400);
                save(&win, &dir, &format!("search-{tag}"));
                if let Some(e) = gtk::prelude::GtkWindowExt::focus(&win).and_then(|f| f.ancestor(gtk::SearchEntry::static_type())).and_downcast::<gtk::SearchEntry>() {
                    e.set_text("alert");
                    e.emit_by_name::<()>("search-changed", &[]);
                    pump(300);
                    save(&win, &dir, &format!("search-typed-{tag}"));
                    e.set_text("zzz");
                    e.emit_by_name::<()>("search-changed", &[]);
                    pump(300);
                    save(&win, &dir, &format!("search-nothing-{tag}"));
                }
                let _ = WidgetExt::activate_action(&win, "win.close-commands", None);
                pump(200);
            }
            if want("camera") {
                let (on, off) = (Tile::with_end(sym::CAMERA, "Phone camera", "cameraswitch"), Tile::with_end(sym::CAMERA, "Phone camera", "cameraswitch"));
                on.set(true, true, "On, click to close", None);
                on.set_end(Some("Switch to front camera"));
                off.set(false, true, "As a picture or webcam", None);
                let grid = TileGrid::new(&[&on, &off], 2);
                alone(grid.root.upcast_ref(), &[], 560, &dir, &format!("camera-{tag}"));
            }
            if want("messages") {
                for (name, otp) in [("alert", None), ("alert-code", Some("482913".to_owned())), ("alert-plain", None)] {
                    let text = if otp.is_some() { "Your code is 482913" } else { "Are we still on for lunch at one? I can book the table by the window, or we take the one in the garden." };
                    let has_picture = name == "alert";
                    ctx.toasts.set_alert_painter(std::rc::Rc::new(move |_, done| {
                        let fill = |c: [u8; 4], side: i32| -> gtk::gdk::Texture {
                            let pixels = gtk::glib::Bytes::from_owned(c.repeat((side * side) as usize));
                            gtk::gdk::MemoryTexture::new(side, side, gtk::gdk::MemoryFormat::R8g8b8a8, &pixels, side as usize * 4).upcast()
                        };
                        done(crate::toasts::AlertLooks {
                            app: has_picture.then(|| fill([0x2b, 0xb7, 0x41, 0xff], 96)),
                            picture: has_picture.then(|| fill([0xe8, 0x8c, 0x6a, 0xff], 112)),
                        })
                    }));
                    ctx.toasts.alert(&conduit_ffi::NotificationItem {
                        key: name.into(),
                        package: "com.example.chat".into(),
                        app_label: "Messages".into(),
                        post_time_ms: 1,
                        is_ongoing: false,
                        is_silent: false,
                        is_call: false,
                        live: None,
                        is_sensitive: false,
                        redacted: false,
                        title: "Asha".into(),
                        text: text.into(),
                        otp,
                        actions: if has_picture {
                            vec![
                                conduit_ffi::NotificationActionItem { index: 0, title: "Reply".into(), has_reply: true },
                                conduit_ffi::NotificationActionItem { index: 1, title: "Mark as read".into(), has_reply: false },
                            ]
                        } else {
                            Vec::new()
                        },
                    });
                    pump(500);
                    save(&win, &dir, &format!("message-{name}-{tag}"));
                    close_toast(&win);
                }
                ctx.toast("Command copied");
                pump(400);
                save(&win, &dir, &format!("message-plain-{tag}"));
                close_toast(&win);
                let calls = crate::toasts::CallPresenter::new(&ctx.toasts, |_| {});
                calls.present(Some(CallCard { kind: CallKind::Incoming, can_control: true, phone: "My phone".into(), caller: Some("Ana Torres".into()), started_ms: 0, rang_here: true, controls: None, sound: Default::default() }));
                pump(500);
                save(&win, &dir, &format!("message-call-{tag}"));
                calls.present(None);
                pump(300);
            }
        }
        if want("popovers") {
            for q in ["", "wi-fi", "zzz"] {
                if let Some(w) = settings::sample_finder(q) {
                    alone(&w, &["mc-panel"], 360, &dir, &format!("all-settings-{}-{scheme}", if q.is_empty() { "open" } else { q }));
                }
            }
            let p = crate::ui::phones::popover(&ctx);
            if let Some(w) = p.child() {
                p.set_child(None::<&gtk::Widget>);
                alone(&w, &["mc-panel"], 420, &dir, &format!("switcher-{scheme}"));
            }
            alone(&crate::ui::first_steps::build(&ctx), &[], 620, &dir, &format!("welcome-{scheme}"));
        }
    }
}

fn close_dialog(win: &adw::ApplicationWindow) {
    if let Some(d) = win.visible_dialog() {
        d.force_close();
    }
    pump(200);
}

fn close_toast(win: &adw::ApplicationWindow) {
    fn cross(w: &gtk::Widget) -> Option<gtk::Button> {
        if let Some(b) = w.downcast_ref::<gtk::Button>().filter(|b| b.has_css_class("circular") && b.parent().is_some_and(|p| p.css_name() == "toast" || p.parent().is_some_and(|p| p.css_name() == "toast"))) {
            return Some(b.clone());
        }
        let mut c = w.first_child();
        while let Some(k) = c {
            if let Some(b) = cross(&k) {
                return Some(b);
            }
            c = k.next_sibling();
        }
        None
    }
    if let Some(b) = cross(win.upcast_ref()) {
        b.emit_clicked();
    }
    pump(400);
}
