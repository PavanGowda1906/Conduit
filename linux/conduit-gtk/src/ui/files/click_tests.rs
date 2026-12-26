//! Quick Look under a real keyboard: GTK in a child process on the compositor of the game tests, with sample files.

use super::*;
use crate::embed::compositor::{Compositor, Do};
use crate::embed::in_child;
use crate::embed::testing::until;

const LEFT: u32 = 0x110;
const ESCAPE: u32 = 1;
const TAB: u32 = 15;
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
        // Tab goes on to the row's own button, which keeps its Space.
        key(TAB).await;
        let on_button = gtk::prelude::GtkWindowExt::focus(&window).is_some_and(|f| f.is::<gtk::Button>());
        key(SPACE).await;
        assert!(!on_button || shown().is_none());
        window.destroy();
    });
}
