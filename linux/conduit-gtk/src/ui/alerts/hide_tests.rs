//! "Hide Sensitive Apps" on the real page: GTK in a child process on the compositor of the game tests, with no phone.
//! What was readable is covered at once, its bubble closes and it leaves Earlier.

use super::*;
use crate::embed::compositor::{Compositor, Do};
use crate::embed::in_child;
use crate::embed::testing::until;
use conduit_ffi::NotificationEvent;
use std::time::Duration;

#[test]
fn hiding_covers_the_page_and_closes_the_bubble() {
    in_child("ui::alerts::hide_tests::child_hides", &[]);
}

/// How often `words` can be read below `w`.
fn readable(w: &gtk::Widget, words: &str) -> usize {
    let here = w.is_mapped() && w.downcast_ref::<gtk::Label>().is_some_and(|l| l.text().contains(words));
    usize::from(here) + std::iter::successors(w.first_child(), |c| c.next_sibling()).map(|c| readable(&c, words)).sum::<usize>()
}

#[test]
#[ignore = "run by hiding_covers_the_page_and_closes_the_bubble"]
fn child_hides() {
    let Some(dir) = std::env::var_os("CONDUIT_GAME_TEST_DIR").map(PathBuf::from) else { return };
    println!();
    let c = Compositor::start(&dir.join("wayland"));
    adw::init().expect("display");
    let app = adw::Application::new(None, gio::ApplicationFlags::NON_UNIQUE);
    let hub = crate::client::ClientHub::new().expect("hub");
    let settings: Rc<RefCell<conduit_platform::settings::Settings>> = Rc::default();
    settings.borrow_mut().hide_sensitive_apps = false;
    let toasts = crate::toasts::Toasts::new(&app, Rc::clone(&hub), Rc::clone(&settings));
    let ctx = Ctx::new(&app, hub, crate::state::AppState::new(), settings, toasts);
    crate::design::snapshot::freeze_motion();
    let store = Rc::clone(&features::start(&ctx).notifications);
    let over = adw::ToastOverlay::new();
    over.set_child(Some(&build(&ctx)));
    ctx.toasts.set_overlay(&over);
    let window = adw::ApplicationWindow::builder().content(&over).default_width(900).default_height(700).build();
    ctx.set_window(&window);
    glib::MainContext::default().block_on(async move {
        window.present();
        until("a window", || c.seen().windows == 1).await;
        c.act(Do::Focus(true));
        until("the keyboard", || window.is_active()).await;
        let alert = |key: &str, text: &str| NotificationItem {
            key: key.into(),
            package: "com.example.bank".into(),
            app_label: "Sample".into(),
            post_time_ms: policy::now_ms(),
            is_ongoing: false,
            is_silent: false,
            is_call: false,
            live: None,
            is_sensitive: false,
            redacted: false,
            title: "Sample title".into(),
            text: text.into(),
            otp: None,
            actions: vec![],
        };
        let phone_says = |e| ctx.hub.dispatch(&HubEvent::Notification(e));
        let hide = |on: bool| {
            ctx.settings.borrow_mut().hide_sensitive_apps = on;
            ctx.state.update(Changes::SETTINGS, |_| {});
        };
        let seen = |words: &str| readable(window.upcast_ref(), words);
        phone_says(NotificationEvent::Toast { item: alert("gone", "left the phone") });
        phone_says(NotificationEvent::Removed { key: "gone".into() });
        let listed = alert("listed", "still listed");
        phone_says(NotificationEvent::Toast { item: listed.clone() });
        until("the row", || seen("still listed") >= 1).await;
        ctx.toasts.alert(&listed);
        until("its bubble", || seen("still listed") == 2).await;
        assert_eq!(store.history().len(), 1);

        // Another setting changes: nothing happens to the alerts.
        ctx.state.update(Changes::SETTINGS, |_| {});
        glib::timeout_future(Duration::from_millis(300)).await;
        assert_eq!((seen("still listed"), store.history().len()), (2, 1));

        // No phone answers here, so all of it is this computer's own doing.
        hide(true);
        until("the cover", || seen("still listed") == 0 && seen("Sample title") == 0).await;
        assert!(store.history().is_empty(), "nobody asked whether that app is a sensitive one");
        assert!(seen("Sample") > 0, "the row itself stays");
        glib::timeout_future(Duration::from_millis(500)).await;
        assert_eq!(seen("still listed"), 0, "and stays covered without an answer");
        window.destroy();
    });
}
