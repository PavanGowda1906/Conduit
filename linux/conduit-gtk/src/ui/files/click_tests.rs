//! Quick Look under a real keyboard and the circles under a real mouse: GTK in a child process on the compositor of
//! the game tests, with sample files.

use super::*;
use crate::embed::compositor::{Compositor, Do};
use crate::embed::in_child;
use crate::embed::testing::until;

const LEFT: u32 = 0x110;
const ESCAPE: u32 = 1;
const TAB: u32 = 15;
const SHIFT: u32 = 42;
const SPACE: u32 = 57;
const END: u32 = 107;

#[test]
fn space_looks_into_the_selected_file_and_closes_again() {
    in_child("ui::files::click_tests::child_looks", &[("CONDUIT_DEMO", "1")]);
}

fn label_with(w: &gtk::Widget, words: &str) -> Option<gtk::Widget> {
    if w.is_mapped() && w.downcast_ref::<gtk::Label>().is_some_and(|l| l.text() == words) {
        return Some(w.clone());
    }
    std::iter::successors(w.first_child(), |c| c.next_sibling()).find_map(|c| label_with(&c, words))
}

#[test]
#[ignore = "run by space_looks_into_the_selected_file_and_closes_again"]
fn child_looks() {
    let Some(dir) = std::env::var_os("CONDUIT_GAME_TEST_DIR").map(std::path::PathBuf::from) else { return };
    println!();
    let c = Compositor::start(&dir.join("wayland"));
    adw::init().expect("display");
    let app = adw::Application::new(None, gio::ApplicationFlags::NON_UNIQUE);
    let hub = crate::client::ClientHub::new().expect("hub");
    let settings: Rc<RefCell<conduit_platform::settings::Settings>> = Rc::default();
    let toasts = crate::toasts::Toasts::new(&app, Rc::clone(&hub), Rc::clone(&settings));
    let ctx = Ctx::new(&app, hub, crate::state::AppState::new(), settings, toasts);
    design::snapshot::freeze_motion();
    let window = adw::ApplicationWindow::builder().content(&build(&ctx)).build();
    ctx.set_window(&window);
    glib::MainContext::default().block_on(async move {
        let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
        let key = async |k| {
            for down in [true, false] {
                c.act(Do::Key(k, down, 0));
                wait(60).await;
            }
            wait(200).await;
        };
        window.present();
        until("a window", || c.seen().windows == 1 && label_with(window.upcast_ref(), "Android").is_some()).await;
        c.act(Do::Focus(true));
        wait(300).await;
        let row = label_with(window.upcast_ref(), "Android").expect("row");
        let b = row.compute_bounds(&window).expect("bounds");
        let (dx, dy) = window.surface_transform();
        c.act(Do::Point(f64::from(b.x() + 6.0) + dx, f64::from(b.y() + b.height() / 2.0) + dy));
        for down in [true, false] {
            c.act(Do::Button(LEFT, down));
            wait(60).await;
        }
        let shown = || window.visible_dialog().map(|d| d.title().to_string());
        key(SPACE).await;
        assert_eq!(shown(), None, "a folder has nothing to look into");
        key(END).await;
        key(SPACE).await;
        assert_eq!(shown().as_deref(), Some("Sample notes.txt"));
        assert!(label_with(window.upcast_ref(), "Only the start is shown here. Open the file to read all of it.").is_some());
        key(SPACE).await;
        assert_eq!(shown(), None, "Space closes it");
        key(SPACE).await;
        assert!(shown().is_some(), "the list has the keyboard again");
        key(ESCAPE).await;
        assert_eq!(shown(), None);
        // Tab goes on to the row's circle and then to its button, which both keep their Space.
        let focus = || gtk::prelude::GtkWindowExt::focus(&window);
        key(TAB).await;
        let circle = focus().and_downcast::<gtk::CheckButton>().expect("the circle comes first");
        assert!(circle.is_active());
        key(SPACE).await;
        assert!(!circle.is_active() && shown().is_none(), "Space takes the file out of the selection");
        key(SPACE).await;
        assert!(circle.is_active() && shown().is_none());
        key(TAB).await;
        let on_button = gtk::prelude::GtkWindowExt::focus(&window).is_some_and(|f| f.is::<gtk::Button>());
        key(SPACE).await;
        assert!(!on_button || shown().is_none());
        window.destroy();
    });
}

#[test]
fn circles_select_files_with_no_key_held() {
    in_child("ui::files::click_tests::child_ticks", &[("CONDUIT_DEMO", "1")]);
}

/// The circle in the row of the file with this name (the chips above have some of the same names).
fn circle_of(w: &gtk::Widget, file: &str) -> gtk::CheckButton {
    fn row(w: &gtk::Widget, file: &str) -> Option<gtk::Widget> {
        if w.has_css_class("fl-row") {
            return label_with(w, file).map(|_| w.clone());
        }
        std::iter::successors(w.first_child(), |c| c.next_sibling()).find_map(|c| row(&c, file))
    }
    row(w, file).expect(file).first_child().and_downcast().expect("a circle")
}

#[test]
#[ignore = "run by circles_select_files_with_no_key_held"]
fn child_ticks() {
    let Some(dir) = std::env::var_os("CONDUIT_GAME_TEST_DIR").map(std::path::PathBuf::from) else { return };
    println!();
    let c = Compositor::start(&dir.join("wayland"));
    adw::init().expect("display");
    let app = adw::Application::new(None, gio::ApplicationFlags::NON_UNIQUE);
    let hub = crate::client::ClientHub::new().expect("hub");
    let settings: Rc<RefCell<conduit_platform::settings::Settings>> = Rc::default();
    let toasts = crate::toasts::Toasts::new(&app, Rc::clone(&hub), Rc::clone(&settings));
    let ctx = Ctx::new(&app, hub, crate::state::AppState::new(), settings, toasts);
    design::snapshot::freeze_motion();
    let page = build(&ctx);
    let window = adw::ApplicationWindow::builder().content(&page).build();
    ctx.set_window(&window);
    glib::MainContext::default().block_on(async move {
        let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
        let top: &gtk::Widget = window.upcast_ref();
        window.present();
        until("a window", || c.seen().windows == 1 && label_with(top, "Android").is_some()).await;
        window.set_default_size(1000, 1000);
        until("room for every folder", || {
            let last = label_with(top, "Recordings").and_then(|l| l.compute_bounds(&page));
            page.width() == 1000 && last.is_some_and(|b| b.y() + b.height() < page.height() as f32)
        })
        .await;
        c.act(Do::Focus(true));
        wait(300).await;
        let click = async |w: &gtk::Widget| {
            let b = w.compute_bounds(&window).expect("bounds");
            let (dx, dy) = window.surface_transform();
            c.act(Do::Point(f64::from(b.x() + b.width() / 2.0) + dx, f64::from(b.y() + b.height() / 2.0) + dy));
            for down in [true, false] {
                c.act(Do::Button(LEFT, down));
                wait(60).await;
            }
        };
        let on = || {
            let all = ["Android", "DCIM", "Documents", "Download", "Movies", "Music", "Pictures", "Recordings"];
            all.into_iter().filter(|n| circle_of(top, n).is_active()).collect::<Vec<_>>()
        };
        // Longer than a double click takes.
        let pause = || wait(700);

        click(circle_of(top, "DCIM").upcast_ref()).await;
        assert_eq!(on(), ["DCIM"]);
        assert!(label_with(top, "Select all").is_some());
        pause().await;
        click(circle_of(top, "Music").upcast_ref()).await;
        assert_eq!(on(), ["DCIM", "Music"], "the rest of the selection stays");
        pause().await;
        click(circle_of(top, "Music").upcast_ref()).await;
        click(circle_of(top, "Music").upcast_ref()).await;
        assert_eq!(on(), ["DCIM", "Music"], "a second click opens nothing");

        let shift_click = async |file: &str| {
            pause().await;
            c.act(Do::Key(SHIFT, true, 1));
            click(circle_of(top, file).upcast_ref()).await;
            c.act(Do::Key(SHIFT, false, 0));
            wait(60).await;
        };
        shift_click("Download").await;
        assert_eq!(on(), ["DCIM", "Download", "Movies", "Music"], "all from the last one up to it");
        pause().await;
        click(circle_of(top, "Movies").upcast_ref()).await;
        assert_eq!(on(), ["DCIM", "Download", "Music"]);
        shift_click("Android").await;
        assert_eq!(on(), ["Android", "DCIM", "Download", "Music"], "nothing between goes after one was taken out");

        pause().await;
        click(&label_with(top, "Select all").expect("the button")).await;
        assert_eq!(on().len(), 8);
        assert!(label_with(top, "Select all").is_none(), "nothing is left to select");
        pause().await;
        click(&label_with(top, "Movies").expect("the row")).await;
        assert_eq!(on(), ["Movies"], "a click on the row selects it alone, as before");
        window.destroy();
    });
}
