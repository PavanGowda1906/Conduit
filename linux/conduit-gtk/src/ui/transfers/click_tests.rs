//! The panel under a real pointer: GTK in a child process on the compositor of the game tests.

use super::*;
use crate::embed::compositor::{Compositor, Do};
use crate::embed::in_child;
use crate::embed::testing::until;
use crate::features::transfers::meter::Snapshot;
use crate::features::transfers::monitor::Row;
use crate::features::transfers::Monitor;

const LEFT: u32 = 0x110;
/// What the compositor gives every window.
const W: i32 = 640;
const H: i32 = 480;

struct Desk {
    c: Compositor,
    window: gtk::Window,
    entry: gtk::Entry,
    /// What a page such as Files has floating in the corner.
    buttons: gtk::Box,
    p: Rc<Panel>,
}

impl Desk {
    /// x, y (from the top), width, height of the panel in the window.
    fn at(&self) -> (i32, i32, i32, i32) {
        let b = self.p.root.compute_bounds(&self.p.overlay).expect("bounds");
        (b.x() as i32, b.y() as i32, b.width() as i32, b.height() as i32)
    }

    async fn point(&self, x: f64, y: f64) {
        let (dx, dy) = self.window.surface_transform();
        self.c.act(Do::Point(x + dx, y + dy));
        wait(40).await;
    }

    async fn over(&self, w: &impl IsA<gtk::Widget>) -> (f64, f64) {
        let b = w.compute_bounds(&self.window).expect("bounds");
        let at = (f64::from(b.x() + b.width() / 2.0), f64::from(b.y() + b.height() / 2.0));
        self.point(at.0, at.1).await;
        at
    }

    async fn button(&self, down: bool) {
        self.c.act(Do::Button(LEFT, down));
        wait(60).await;
    }

    fn shows(&self, f: impl FnOnce(&mut Monitor)) {
        let mut m = Monitor::default();
        f(&mut m);
        self.p.transfers.set_sample(m);
    }
}

async fn wait(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await;
}

fn runs(m: &mut Monitor) {
    let row = |done| Row {
        file: Snapshot { id: 1, name: "a very long name of a file that does not fit into the panel at all.bin".into(), incoming: true, total: 100, done },
        state: FileState::Running,
    };
    m.apply(vec![row(10)], 0.0, 0, &Last::default());
    m.apply(vec![row(40)], 1.0, 0, &Last::default());
}

#[test]
fn the_panel_opens_moves_and_never_takes_the_focus() {
    in_child("ui::transfers::click_tests::child", &[]);
}

#[test]
#[ignore = "run by the_panel_opens_moves_and_never_takes_the_focus"]
fn child() {
    let Some(dir) = std::env::var_os("CONDUIT_GAME_TEST_DIR").map(std::path::PathBuf::from) else { return };
    println!();
    let c = Compositor::start(&dir.join("wayland"));
    adw::init().expect("display");
    let app = adw::Application::new(None, gtk::gio::ApplicationFlags::NON_UNIQUE);
    let hub = crate::client::ClientHub::new().expect("hub");
    let settings: Rc<RefCell<conduit_platform::settings::Settings>> = Rc::default();
    let toasts = crate::toasts::Toasts::new(&app, Rc::clone(&hub), Rc::clone(&settings));
    let ctx = Ctx::new(&app, hub, crate::state::AppState::new(), settings, toasts);

    let dock = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dock.set_size_request(500, 56);
    dock.set_halign(gtk::Align::Center);
    dock.set_valign(gtk::Align::End);
    dock.set_margin_bottom(18);
    dock.set_vexpand(true);
    let entry = gtk::Entry::new();
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.append(&entry);
    page.append(&dock);
    let overlay = gtk::Overlay::new();
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    buttons.set_size_request(250, 56);
    buttons.set_halign(gtk::Align::End);
    buttons.set_valign(gtk::Align::End);
    buttons.set_margin_bottom(92);
    buttons.set_visible(false);
    keep_clear_of(&buttons);
    let pages = gtk::Overlay::new();
    pages.set_child(Some(&page));
    pages.add_overlay(&buttons);
    overlay.set_child(Some(&pages));
    let transfers = Rc::clone(&crate::features::start(&ctx).transfers);
    let p = Panel::new(&ctx, transfers, &overlay, dock.upcast_ref());
    let window = gtk::Window::builder().child(&overlay).default_width(W).default_height(H).decorated(false).build();
    glib::MainContext::default().block_on(async move {
        let d = Desk { c, window, entry, buttons, p };
        d.window.present();
        until("a window", || d.c.seen().windows == 1 && d.p.overlay.width() == W).await;
        d.c.act(Do::Focus(true));
        d.entry.grab_focus();
        wait(300).await;
        let focus = gtk::prelude::GtkWindowExt::focus(&d.window);
        assert!(focus.is_some() && !d.p.root.is_visible());
        opens(&d).await;
        moves(&d, &ctx).await;
        cancels(&d).await;
        results(&d, &dir).await;
        assert_eq!(gtk::prelude::GtkWindowExt::focus(&d.window), focus, "no click took the focus");
        d.window.destroy();
    });
}

async fn opens(d: &Desk) {
    d.point(20.0, 200.0).await;
    d.shows(runs);
    wait(100).await;
    let (x, y, w, h) = d.at();
    // In the corner, but above the dock, which reaches under it.
    assert_eq!((x + w, w), (W - 14, SMALL_W));
    assert_eq!(y + h, H - 18 - 56 - 10);
    assert_eq!(d.p.trailing.text(), "40%");
    d.over(&d.p.title).await;
    wait(100).await;
    let (ox, oy, ow, oh) = d.at();
    assert_eq!((ox + ow, ow, oy + oh), (W - 14, OPEN_W, y + h), "it grows up and to the left");
    assert!(oh > h + 100 && d.p.graph.root.is_visible() && d.p.rows[0].root.is_visible());
    d.point(20.0, 200.0).await;
    assert!(d.p.open.get(), "not at once");
    wait(500).await;
    assert_eq!(d.at(), (x, y, w, h));
    d.buttons.set_visible(true);
    wait(100).await;
    assert_eq!(d.at(), (x, H - 92 - 56 - 10 - h, w, h), "the page's buttons stay free");
    d.buttons.set_visible(false);
    wait(100).await;
    assert_eq!(d.at(), (x, y, w, h));
}

async fn moves(d: &Desk, ctx: &Ctx) {
    let (x, y, ..) = d.at();
    let (px, py) = d.over(&d.p.dot).await;
    wait(100).await;
    let open = d.at();
    d.button(true).await;
    // A tremble is not a drag.
    d.point(px + 1.0, py + 1.0).await;
    assert_eq!(d.at(), open);
    for i in 1..=10 {
        d.point(px - 10.0 * f64::from(i), py - 6.0 * f64::from(i)).await;
    }
    let held = d.at();
    assert_eq!((held.0, held.1), (open.0 - 100, open.1 - 60), "it follows the pointer");
    d.button(false).await;
    wait(100).await;
    assert_eq!(d.at(), held, "it stays where it was dropped");
    let saved = Anchor::read(ctx.settings.borrow().extra.get(Anchor::KEY)).expect("remembered");
    d.point(20.0, 460.0).await;
    wait(500).await;
    let small = d.at();
    assert_eq!(small.2, SMALL_W);
    assert!((f64::from(small.0 + small.2 / 2) - saved.x).abs() <= 1.0, "small, on the same spot: {small:?} {saved:?}");
    assert_ne!((small.0, small.1), (x, y));
}

/// A copy this computer started has Cancel; the row then says so, and nothing is red.
async fn cancels(d: &Desk) {
    use crate::features::transfers::monitor::FileState::{Cancelled, Running};
    let row = |state| Row { file: Snapshot { id: 1, name: "a.zip".into(), incoming: false, total: 100, done: 40 }, state };
    let shows = |state| d.shows(|m| {
        m.apply(vec![row(state)], 0.0, 0, &Last::default());
    });
    let r = &d.p.rows[0];
    d.over(&d.p.dot).await;
    shows(Running);
    wait(100).await;
    assert!(d.p.open.get() && !r.cancel.is_visible(), "a copy somebody else started");
    let stopped = Rc::new(Cell::new(0));
    let s = Rc::clone(&stopped);
    d.p.transfers.copies.begin(true, || "a.zip".to_owned(), move || s.set(s.get() + 1));
    shows(Running);
    wait(100).await;
    d.over(&r.cancel).await;
    d.button(true).await;
    d.button(false).await;
    until("stopped", || stopped.get() == 1).await;
    assert!(!r.cancel.is_visible());
    shows(Cancelled);
    wait(100).await;
    assert!(r.bar.has_css_class("tp-stopped") && !r.bar.has_css_class("tp-failed"));
    assert!(!d.p.dot.has_css_class("px-failed"));
    d.point(20.0, 460.0).await;
    wait(500).await;
}

async fn results(d: &Desk, dir: &std::path::Path) {
    let file = dir.join("a.txt");
    std::fs::write(&file, "x").expect("file");
    let saved = |file: &std::path::Path| Receipt { files: vec![file.into()], total: 1, failure: None, can_open: true };
    let r = saved(&file);
    d.shows(|m| {
        m.show_receipt(r, &Last::default());
    });
    wait(100).await;
    assert_eq!((d.p.title.text().as_str(), d.p.detail.text().as_str()), ("Saved to Downloads/Conduit", "a.txt"));
    let buttons = || {
        let line = d.p.actions.first_child().expect("buttons");
        let all = std::iter::successors(line.first_child(), |w| w.next_sibling());
        all.collect::<Vec<gtk::Widget>>()
    };
    let label = |i: usize| buttons()[i].downcast_ref::<gtk::Button>().and_then(|b| b.label()).unwrap_or_default();
    assert_eq!([label(0), label(1), label(2)], ["Open", "Show in folder", "Copy"]);
    let click = async |i: usize| {
        // It opens under the pointer first, and the button moves.
        d.over(&buttons()[i]).await;
        wait(100).await;
        d.over(&buttons()[i]).await;
        d.button(true).await;
        d.button(false).await;
    };
    click(2).await;
    until("copied", || label(2) == "Copied").await;
    assert!(!buttons()[3].is_visible());

    std::fs::remove_file(&file).expect("removed");
    click(1).await;
    until("the note", || buttons()[3].is_visible()).await;
    assert_eq!(buttons()[3].downcast_ref::<gtk::Label>().expect("note").text(), "Moved or deleted");

    let close = d.p.trailing.next_sibling().expect("close");
    d.over(&close).await;
    d.button(true).await;
    d.button(false).await;
    until("closed", || !d.p.root.is_visible()).await;
    assert!(d.p.transfers.with(|m| m.receipt.is_none()));
}
