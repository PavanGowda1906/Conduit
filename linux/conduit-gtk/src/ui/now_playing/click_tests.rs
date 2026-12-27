//! The card under a real pointer: GTK in a child process on the compositor of the game tests, and a phone that
//! only writes down what it is asked.

use super::*;
use crate::embed::compositor::{Compositor, Do};
use crate::embed::in_child;
use crate::embed::testing::until;
use crate::state::{empty_telemetry, AppState};
use conduit_ffi::{ConnState, PlayerButtonInfo, PlayerInfo, PlayerRatingKind};

const LEFT: u32 = 0x110;
const LENGTH: i64 = 200_000;

struct Desk {
    c: Compositor,
    window: gtk::Window,
    card: Rc<NowPlaying>,
    sent: Rc<RefCell<Vec<String>>>,
    ctx: Ctx,
}

impl Desk {
    /// The place `part` of the way along `w`, on the window's surface.
    fn at(&self, w: &impl IsA<gtk::Widget>, part: f64) -> (f64, f64) {
        let b = w.compute_bounds(&self.window).expect("bounds");
        let (dx, dy) = self.window.surface_transform();
        (f64::from(b.x()) + f64::from(b.width()) * part + dx, f64::from(b.y() + b.height() / 2.0) + dy)
    }

    async fn point(&self, (x, y): (f64, f64)) {
        self.c.act(Do::Point(x, y));
        wait(40).await;
    }

    async fn button(&self, down: bool) {
        self.c.act(Do::Button(LEFT, down));
        wait(60).await;
    }

    async fn click(&self, w: &impl IsA<gtk::Widget>, part: f64) {
        self.point(self.at(w, part)).await;
        self.button(true).await;
        self.button(false).await;
        wait(120).await;
    }

    /// What reached the phone since the last call.
    fn sent(&self) -> Vec<String> {
        self.sent.take()
    }

    fn plays(&self, title: &str) {
        report(&self.ctx, title, true, None);
        self.card.render();
    }
}

/// What the phone says it plays.
fn report(ctx: &Ctx, title: &str, playing: bool, picture: Option<Vec<u8>>) {
    let media = MediaInfo {
        available: true,
        package: "a.player".into(),
        title: title.into(),
        artist: "Somebody".into(),
        album: String::new(),
        is_playing: playing,
        can_next: true,
        can_prev: true,
        artwork_jpeg: picture,
    };
    ctx.state.update(Changes::ALL, move |d| {
        d.session.state = ConnState::Active;
        let mut t = d.telemetry.take().unwrap_or_else(empty_telemetry);
        t.media = media;
        d.telemetry = Some(t);
    });
}

fn info() -> PlayerInfo {
    PlayerInfo {
        available: true,
        package: "a.player".into(),
        is_advancing: true,
        position_ms: 20_000,
        duration_ms: LENGTH,
        speed_milli: 1000,
        can_seek: true,
        can_set_speed: false,
        rating_kind: PlayerRatingKind::Heart,
        rating: PlayerRating::None,
        volume: 5,
        volume_max: 15,
        buttons: vec![PlayerButtonInfo { id: "shuffle".into(), label: "Shuffle".into(), icon: 0 }],
    }
}

fn seconds(s: &str) -> i64 {
    s.split(':').fold(0, |n, p| n * 60 + p.parse::<i64>().expect("time"))
}

fn sought(s: &str) -> i64 {
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    assert!(s.starts_with("Seek"), "{s}");
    digits.parse().expect("position")
}

async fn wait(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await;
}

#[test]
fn the_card_follows_the_mouse() {
    in_child("ui::now_playing::click_tests::child_clicks", &[]);
}

/// GTK on its own compositor, in the child process; `None` in the parent.
fn start() -> Option<(Compositor, Ctx)> {
    let dir = std::env::var_os("CONDUIT_GAME_TEST_DIR")?;
    println!();
    let c = Compositor::start(&std::path::PathBuf::from(dir).join("wayland"));
    adw::init().expect("display");
    let app = adw::Application::new(None, gtk::gio::ApplicationFlags::NON_UNIQUE);
    let hub = crate::client::ClientHub::new().expect("hub");
    let settings: Rc<RefCell<conduit_platform::settings::Settings>> = Rc::default();
    let toasts = crate::toasts::Toasts::new(&app, Rc::clone(&hub), Rc::clone(&settings));
    Some((c, Ctx::new(&app, hub, AppState::new(), settings, toasts)))
}

#[test]
fn the_theme_follows_the_picture() {
    in_child("ui::now_playing::click_tests::child_theme", &[]);
}

#[test]
#[ignore = "run by the_theme_follows_the_picture"]
fn child_theme() {
    use crate::design::picture;
    let Some((_c, ctx)) = start() else { return };
    let theme = crate::theme::install(&ctx);
    crate::design::install(&ctx);
    let art = crate::features::start(&ctx).art.clone();
    let cover = |[r, g, b]: [u8; 3]| {
        let mut p = crate::design::backdrop::Pixels::new(64, 64);
        for px in p.rgba.as_chunks_mut::<4>().0 {
            *px = [r, g, b, 255];
        }
        Some(p.texture().save_to_png_bytes().to_vec())
    };
    let (red, blue) = (cover([200, 40, 40]), cover([40, 60, 200]));
    glib::MainContext::default().block_on(async move {
        let hue = || theme.active().map(|a| a.roles.primary_container.hsb().0).unwrap_or(-1.0);
        let is_red = || !(0.12..=0.88).contains(&hue());
        let colors = || theme.active().map(|a| (a.roles, a.name));
        let own = colors();
        let normal = || !picture::is_shown() && colors() == own;

        // Chosen while something plays already.
        report(&ctx, "One", true, red.clone());
        until("the picture", || art.art().is_some()).await;
        assert!(normal(), "only the card has the picture");
        theme.set_dynamic_source(DynamicSource::NowPlaying);
        until("its colours", || picture::is_shown() && is_red()).await;
        assert_eq!(theme.status_line(), "Following the album art of what's playing.");

        // The short pause between two songs changes nothing; a longer one gives the chosen theme back, and playing
        // on the colours.
        report(&ctx, "One", false, red.clone());
        wait(250).await;
        assert!(is_red() && picture::is_shown(), "a short pause");
        report(&ctx, "One", true, red.clone());
        wait(700).await;
        assert!(is_red() && picture::is_shown(), "it plays on");
        report(&ctx, "One", false, red.clone());
        until("the chosen theme", normal).await;
        report(&ctx, "One", true, red.clone());
        until("its colours again", || picture::is_shown() && is_red()).await;

        // The next track: its title comes first and its picture later, with the old one until then.
        report(&ctx, "Two", true, None);
        wait(300).await;
        assert!(is_red() && picture::is_shown(), "no gap between two pictures");
        report(&ctx, "Two", true, blue.clone());
        until("the next colours", || (0.55..0.75).contains(&hue())).await;

        // One without a picture.
        report(&ctx, "Three", true, None);
        until("the chosen theme without a picture", normal).await;
        assert!(art.art().is_none() && theme.status_line().starts_with("Nothing playing with artwork"));

        // Chosen before the picture arrives, and switched off again.
        report(&ctx, "Four", true, blue);
        until("the last picture", || art.art().is_some()).await;
        assert!(picture::is_shown() && (0.55..0.75).contains(&hue()));
        theme.set_dynamic_source(DynamicSource::Off);
        until("the chosen theme again", normal).await;
        assert!(art.art().is_some(), "the card keeps its picture");
    });
}

#[test]
#[ignore = "run by the_card_follows_the_mouse"]
fn child_clicks() {
    let Some((c, ctx)) = start() else { return };
    let features = crate::features::start(&ctx);
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    features.player.sent.replace(Some(Rc::clone(&sent)));
    let card = NowPlaying::new(&ctx, &features);
    let window = gtk::Window::builder().child(&card.root).default_width(1000).default_height(320).decorated(false).build();
    glib::MainContext::default().block_on(async move {
        let d = Desk { c, window, card, sent, ctx };
        d.plays("First");
        features.player.receive(info());
        d.window.present();
        until("a window", || d.c.seen().windows == 1 && d.card.scale.width() > 200).await;
        d.c.act(Do::Focus(true));
        wait(300).await;
        // First: a seek of another test would still hold its place.
        a_live_stream(&d, &features.player).await;
        clicks(&d).await;
        a_heart(&d, &features.player).await;
        time_line(&d).await;
        volume(&d).await;
        an_older_phone(&d, &features.player).await;
        sound_output(&d).await;
        d.window.destroy();
    });
}

async fn clicks(d: &Desk) {
    d.click(&d.card.play, 0.5).await;
    assert_eq!(d.sent(), ["Pause"]);
    assert_eq!(d.card.play.tooltip_text().as_deref(), Some("Play"), "shown before the phone answers");
    d.click(&d.card.play, 0.5).await;
    assert_eq!(d.sent(), ["Play"]);
    d.click(&d.card.next, 0.5).await;
    d.click(&d.card.prev, 0.5).await;
    assert_eq!(d.sent(), ["Next", "Prev"]);

    let items: Vec<_> = d.card.items.borrow().iter().map(|b| (b.id.clone(), b.widget.clone())).collect();
    let mut all = Vec::new();
    for (_, w) in &items {
        d.click(w, 0.5).await;
        all.append(&mut d.sent());
    }
    assert_eq!(all.len(), items.len(), "one command for each button: {all:?}");
    assert!(all.iter().any(|s| s == "Button shuffle"), "{all:?}");
    let jumps: Vec<i64> = all.iter().filter(|s| s.starts_with("Seek")).map(|s| sought(s)).collect();
    assert_eq!(jumps.len(), 2, "ten seconds back and on: {all:?}");
}

/// Only for an app without buttons of its own. A second click takes it back.
async fn a_heart(d: &Desk, player: &Rc<PhonePlayer>) {
    player.receive(PlayerInfo { buttons: Vec::new(), ..info() });
    wait(100).await;
    let heart = d.card.items.borrow().iter().find(|b| b.id == Item::Heart.id()).map(|b| b.widget.clone()).expect("heart");
    d.click(&heart, 0.5).await;
    d.click(&heart, 0.5).await;
    assert_eq!(d.sent(), ["Rate Up", "Rate None"]);
}

async fn time_line(d: &Desk) {
    // A jump the phone never confirmed is taken back after a while: not in the middle of this.
    wait(crate::features::player::rules::Optimism::PATIENCE as u64 + 200).await;
    // It moves by itself.
    let before = seconds(&d.card.elapsed.text());
    wait(2_200).await;
    let after = seconds(&d.card.elapsed.text());
    assert!((1..=4).contains(&(after - before)), "{before} -> {after}");

    // Held: nothing is sent, the label shows the place under the pointer and stays there.
    d.point(d.at(&d.card.scale, 0.3)).await;
    d.button(true).await;
    for part in [0.4, 0.55, 0.75] {
        d.point(d.at(&d.card.scale, part)).await;
    }
    let held = seconds(&d.card.elapsed.text());
    assert!((140..=160).contains(&held), "{held}");
    // Every change counts: a tick that moves the line is undone by the pointer's next event.
    let changes: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = Rc::clone(&changes);
    let watch = d.card.elapsed.connect_label_notify(move |l| seen.borrow_mut().push(l.text().into()));
    wait(1_300).await;
    d.card.elapsed.disconnect(watch);
    assert_eq!(*changes.borrow(), [""; 0], "the clock leaves a held line alone");
    assert_eq!(d.sent(), [""; 0], "nothing before the release");
    d.button(false).await;
    wait(100).await;
    let sent = d.sent();
    assert_eq!(sent.len(), 1, "one seek: {sent:?}");
    assert!((140_000..=160_000).contains(&sought(&sent[0])), "{sent:?}");
    assert!((held - 1..=held + 2).contains(&seconds(&d.card.elapsed.text())), "stays where it was put");

    // A click without a drag.
    d.click(&d.card.scale, 0.1).await;
    let sent = d.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!((10_000..=30_000).contains(&sought(&sent[0])), "{sent:?}");

    // Another track begins under the held pointer: that place meant the old one.
    d.point(d.at(&d.card.scale, 0.5)).await;
    d.button(true).await;
    d.plays("Second");
    d.button(false).await;
    wait(100).await;
    assert_eq!(d.sent(), [""; 0]);
}

async fn volume(d: &Desk) {
    d.point(d.at(&d.card.volume_scale, 0.35)).await;
    d.button(true).await;
    for part in [0.5, 0.6, 0.7, 0.8] {
        d.point(d.at(&d.card.volume_scale, part)).await;
    }
    d.button(false).await;
    wait(200).await;
    let sent = d.sent();
    let level = d.card.volume_scale.value();
    assert!((11.0..=13.0).contains(&level), "{level}");
    assert_eq!(sent.last(), Some(&format!("Volume {level}")), "the last level arrives: {sent:?}");
    d.click(&d.card.mute, 0.5).await;
    assert_eq!(d.sent(), ["Volume 0"]);
    d.click(&d.card.mute, 0.5).await;
    assert_eq!(d.sent(), [format!("Volume {level}")]);
}

/// A live stream: the time runs, there is no end to show, and the line can't be dragged.
async fn a_live_stream(d: &Desk, player: &Rc<PhonePlayer>) {
    player.receive(PlayerInfo { duration_ms: -1, position_ms: 65_000, can_seek: true, ..info() });
    wait(200).await;
    let time = d.card.elapsed.text();
    assert!(d.card.timeline.is_visible() && (65..=68).contains(&seconds(&time)), "{time}");
    assert!(!d.card.total.is_visible() && !d.card.scale.is_sensitive());
    d.click(&d.card.scale, 0.7).await;
    assert!(d.sent().is_empty() && d.card.drag.borrow().is_none());
    player.receive(info());
    wait(200).await;
    assert!(d.card.total.is_visible() && d.card.scale.is_sensitive());
}

/// A phone app without player controls: a title and three buttons, no empty time line or volume.
async fn an_older_phone(d: &Desk, player: &Rc<PhonePlayer>) {
    player.receive(PlayerInfo { available: false, ..info() });
    d.plays("Third");
    wait(200).await;
    assert!(!d.card.timeline.is_visible() && !d.card.volume.is_visible());
    assert!(d.card.items.borrow().is_empty() && !d.card.beside.is_visible());
    assert_eq!(d.card.title.text(), "Third");
    d.click(&d.card.play, 0.5).await;
    d.click(&d.card.next, 0.5).await;
    assert_eq!(d.sent(), ["Pause", "Next"]);
}

/// The icon beside the app's name opens the picker; choosing this computer fills the icon.
async fn sound_output(d: &Desk) {
    let b = &d.card.outputs[0];
    let view = |output| Some(View { output, carried: false, available: true });
    b.sample.set(view(Output::Phone));
    b.render();
    assert!(!b.button.has_css_class("np-on"));
    d.click(&b.button, 0.5).await;
    let menu = b.button.popover().expect("menu");
    // It is filled when it opens; the test compositor has no menus that stay open.
    until("the picker", || menu.child().is_some()).await;
    let rows = || {
        let list = menu.child().expect("list");
        std::iter::successors(list.first_child(), |w| w.next_sibling()).filter_map(|w| w.downcast::<gtk::Button>().ok()).collect::<Vec<_>>()
    };
    assert_eq!(rows().len(), 2);
    assert!(rows()[0].has_css_class("np-chosen") && !rows()[1].has_css_class("np-chosen"));
    // A row's click is what the sound goes by.
    let sound = Rc::clone(&crate::features::start(&d.ctx).phone_sound);
    assert_eq!(sound.view().output, Output::Phone);
    rows()[1].emit_clicked();
    until("the computer", || sound.view().output == Output::Computer).await;
    b.sample.set(view(Output::Computer));
    menu.set_child(Some(&b.picker()));
    rows()[0].emit_clicked();
    until("the phone", || sound.view().output == Output::Phone).await;
    b.render();
    assert!(b.button.has_css_class("np-on"));
}
