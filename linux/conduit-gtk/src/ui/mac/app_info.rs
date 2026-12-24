//! An app's details, like "Get Info": what it is, what it holds, what it may do, and what to do with it.

use super::apps::{dress, View};
use crate::design::mac::{button, dialog, primary, section, small, strong, AppTile, Kind, List, Row, Section};
use crate::features::app_windows::Orientation;
use crate::ui::alerts::one_phone;
use crate::ui::apps::catalog::{about_rows, count_text, display_name, human_size, Catalog, SizesState};
use adw::prelude::*;
use conduit_ffi::AppInfo;
use conduit_scrcpy::shell::{self, apps::PackageDetails};
use std::rc::Rc;

/// A list of facts, lower than one of things to press.
fn facts(s: &Section) -> List {
    let l = List::new();
    l.root.add_css_class("compact");
    s.add(&l.root);
    l
}

fn fact(l: &List, name: &str, value: &str) {
    let r = Row::new(name).detail(value);
    r.detail.remove_css_class("mac-tiny");
    r.detail.add_css_class("mac-small");
    r.detail.set_selectable(true);
    // Not the first thing the keyboard lands on.
    r.detail.set_can_focus(false);
    r.detail.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    l.add(&r);
}

fn note(l: &List, s: &str) {
    let r = Row::new(s).wrap();
    r.title.add_css_class("mac-mut");
    l.add(&r);
}

pub(super) fn present(view: &Rc<View>, app: &AppInfo) {
    let cat = &view.cat;
    let (package, name) = (app.package.clone(), display_name(app).to_owned());
    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    let scroll = gtk::ScrolledWindow::new();
    scroll.add_css_class("mac-scroll");
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    scroll.set_max_content_height(600);
    scroll.set_child(Some(&body));

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let tile = AppTile::new(52);
    dress(&tile, cat, app);
    head.append(&tile);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    words.set_valign(gtk::Align::Center);
    words.append(&strong(if app.is_system { "System app" } else { "Downloaded app" }));
    let id = small(&package);
    id.add_css_class("mac-mono");
    id.set_selectable(true);
    id.set_can_focus(false);
    id.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    words.append(&id);
    head.append(&words);
    body.append(&head);

    let about = section("About");
    let about_list = facts(&about);
    for (k, v) in about_rows(app, None) {
        fact(&about_list, k, &v);
    }
    body.append(&about.root);

    let storage = section("Storage");
    let storage_list = facts(&storage);
    note(&storage_list, "Measuring…");
    body.append(&storage.root);

    let allowed = section("Permissions");
    let allowed_list = facts(&allowed);
    note(&allowed_list, "Asking the phone…");
    body.append(&allowed.root);

    let manage = section("Manage");
    let manage_list = List::new();
    manage.add(&manage_list.root);
    body.append(&manage.root);

    let close = button("Close", None, Kind::Normal);
    let open = primary(if cat.is_open(&package) { "Show its window" } else { "Open in a window" }, None);
    let d = dialog(&name, &scroll, &[close.clone(), open.clone()]);
    let shut = {
        let d = d.downgrade();
        move || {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        }
    };
    let s = shut.clone();
    close.connect_clicked(move |_| s());
    let (c, a, s) = (Rc::downgrade(cat), app.clone(), shut.clone());
    open.connect_clicked(move |_| {
        s();
        match c.upgrade() {
            Some(c) if c.is_open(&a.package) => c.show_window(&a.package),
            Some(c) => c.open_window(&a.package, display_name(&a), Orientation::Portrait),
            None => {}
        }
    });

    let act = |title: &str, line: &str, verb: &str, kind: Kind, f: Box<dyn Fn(&Rc<Catalog>)>| {
        let b = button(verb, None, kind);
        let weak = Rc::downgrade(cat);
        b.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                f(&c);
            }
        });
        manage_list.add(&Row::new(title).subtitle(line).wrap().trailing(&b));
    };
    let (p, n) = (package.clone(), name.clone());
    act("Android's App info", "Opens it on the phone's screen", "Open", Kind::Normal, Box::new(move |c| c.open_app_info(&p, &n)));
    let (p, n) = (package.clone(), name.clone());
    act("Stop the app", "Ends all its processes. Its data stays.", "Force stop", Kind::Normal, Box::new(move |c| c.force_stop(&p, &n)));
    let (p, n, list) = (package.clone(), name.clone(), storage_list.clone());
    act(
        "Cached files",
        "Deletes what the app can download again. Accounts and data stay.",
        "Clear cache",
        Kind::Normal,
        Box::new(move |c| {
            let list = list.clone();
            c.clear_cache(&p, &n, move |_| {
                list.clear();
                note(&list, "Cache cleared. Android updates its figures on its own schedule.");
            });
        }),
    );
    if shell::can_uninstall(&package, app.is_system) {
        let (weak, a, s) = (Rc::downgrade(view), app.clone(), shut);
        act("Remove from the phone", "Deletes the app and its data, after asking", "Uninstall…", Kind::Destructive, Box::new(move |_| {
            s();
            if let Some(v) = weak.upgrade() {
                v.ask_uninstall(&a);
            }
        }));
    }

    one_phone(&cat.ctx, &d);
    adw::prelude::AdwDialogExt::set_focus(&d, Some(&open));
    d.present(cat.ctx.window().as_ref());

    let (list, p) = (storage_list, package);
    cat.load_sizes(Some(Box::new(move |c: &Rc<Catalog>| {
        list.clear();
        match (c.sizes_state.get(), c.sizes.borrow().get(&p)) {
            (SizesState::Loaded, Some(s)) => {
                for (k, v) in [("App", s.app), ("Data", s.data), ("Cache", s.cache), ("Total", s.total())] {
                    fact(&list, k, &human_size(v));
                }
            }
            (SizesState::Loaded, None) => note(&list, "Android hasn't measured this app yet."),
            _ => note(&list, "The phone didn't report the sizes."),
        }
    })));
    let shown = app.clone();
    cat.load_details(app, move |r| match r {
        Ok(d) => {
            about_list.clear();
            for (k, v) in about_rows(&shown, Some(&d)) {
                fact(&about_list, k, &v);
            }
            permissions(&allowed_list, &d);
        }
        Err(why) => {
            allowed_list.clear();
            note(&allowed_list, why);
        }
    });
}

fn permissions(l: &List, d: &PackageDetails) {
    l.clear();
    let groups = d.granted_groups();
    if groups.is_empty() {
        note(l, "No sensitive permissions are allowed.");
    } else {
        l.add(&Row::new("Allowed").subtitle(&groups.join(", ")).wrap());
    }
    let denied = match d.denied_count() {
        0 => String::new(),
        n => format!(", {n} not allowed"),
    };
    note(l, &format!("{}{denied}", count_text(d.requested.len(), "permission requested", "permissions requested")));
}
