//! Every setting can be reached: by its name from other pages and the search, and with the Tab key.

use super::*;
use crate::embed::compositor::{Compositor, Do};
use crate::embed::in_child;
use crate::embed::testing::until;

const TAB: u32 = 15;

#[test]
fn every_setting_is_reached_by_its_name_and_by_tab() {
    in_child("ui::settings::reach_tests::child_reaches", &[("CONDUIT_DEMO", "1")]);
}

fn switches(w: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
    if w.is_mapped() && w.is_sensitive() && w.is::<gtk::Switch>() {
        out.push(w.clone());
    }
    for c in std::iter::successors(w.first_child(), |c| c.next_sibling()) {
        switches(&c, out);
    }
}

#[test]
#[ignore = "run by every_setting_is_reached_by_its_name_and_by_tab"]
fn child_reaches() {
    let Some(dir) = std::env::var_os("CONDUIT_GAME_TEST_DIR").map(std::path::PathBuf::from) else { return };
    println!();
    let c = Compositor::start(&dir.join("wayland"));
    adw::init().expect("display");
    let app = adw::Application::new(None, gtk::gio::ApplicationFlags::NON_UNIQUE);
    let hub = crate::client::ClientHub::new().expect("hub");
    let settings: Rc<RefCell<conduit_platform::settings::Settings>> = Rc::default();
    let toasts = crate::toasts::Toasts::new(&app, Rc::clone(&hub), Rc::clone(&settings));
    let ctx = Ctx::new(&app, hub, crate::state::AppState::new(), settings, toasts);
    crate::design::snapshot::freeze_motion();
    let page = build(&ctx);
    let window = adw::ApplicationWindow::builder().default_width(1000).default_height(700).content(&page).build();
    ctx.set_window(&window);
    glib::MainContext::default().block_on(async move {
        let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
        window.present();
        until("a window", || c.seen().windows == 1 && page.is_mapped()).await;
        c.act(Do::Focus(true));
        wait(300).await;
        let scroll = PAGE.with(|p| p.borrow().upgrade()).expect("page");

        // "Screen" is there with two of them only.
        let ids = INDEX.iter().map(|e| e.id).filter(|id| *id != "pc_monitor").chain(PANELS.iter().copied());
        let mut lost = Vec::new();
        for id in ids {
            scroll.vadjustment().set_value(0.0);
            scroll_to(&scroll, id);
            // It takes two frames; a busy computer needs longer for them.
            let mut there = false;
            for _ in 0..25 {
                wait(80).await;
                let seen = find_named(&page, id).filter(|w| w.is_mapped()).and_then(|w| w.compute_bounds(&scroll));
                there = seen.is_some_and(|b| b.y() >= -1.0 && b.y() < scroll.height() as f32);
                if there {
                    break;
                }
            }
            if !there {
                lost.push(id);
            }
        }
        assert!(lost.is_empty(), "not reached: {lost:?}");

        let mut left = Vec::new();
        switches(&page, &mut left);
        assert!(left.len() > 12, "{} switches", left.len());
        gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
        for _ in 0..400 {
            for down in [true, false] {
                c.act(Do::Key(TAB, down, 0));
            }
            wait(8).await;
            if let Some(f) = gtk::prelude::GtkWindowExt::focus(&window) {
                left.retain(|s| *s != f);
            }
            if left.is_empty() {
                break;
            }
        }
        let names: Vec<_> = left.iter().filter_map(|s| s.ancestor(gtk::ListBoxRow::static_type())).map(|r| r.widget_name()).collect();
        assert!(left.is_empty(), "Tab never reaches {names:?}");

        window.set_default_size(360, 700);
        until("a narrow page", || page.width() == 360).await;
        let needs = page.first_child().map(|c| c.measure(gtk::Orientation::Horizontal, -1).0);
        assert!(needs.is_some_and(|w| w <= 360), "{needs:?} px");
        window.destroy();
    });
}
