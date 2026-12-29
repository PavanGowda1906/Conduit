//! The phone's screen as a part of Conduit's own window: what the Mirror page and the single-window
//! PC Mode share. The native engine (`conduit-mirror`) brings pictures, sound and input; `video`
//! decodes; this module joins them, keeps the picture up through rotations, quality changes and lost
//! cables, and turns desktop input into Android input.
//!
//! ```ignore
//! // Mirror
//! let session = Session::new(&ctx);
//! let view = Surface::new(&session, SurfaceOptions::mirror());
//! session.start(SessionOptions::mirror(&prefs::mirror_options(&ctx.settings.borrow())));
//! session.connect_changed(...);          // read session.state() again
//!
//! // PC Mode: the display has the view's size and follows it
//! let view = Surface::new(&session, SurfaceOptions::desktop(right_click));
//! session.start(SessionOptions::desktop(&options, true));
//! ...
//! session.stop().await;                  // the phone is clean: restore its settings now
//! ```
//!
//! A view that draws the picture itself uses [`Session::paintable`] and [`Input::attach`] with its own
//! [`Placement`], and [`Session::resize_display`] for a flexible display.
//!
//! | File | Contents |
//! |---|---|
//! | `session.rs` | [`Session`]: state, retries, quality restarts, sound, numbers |
//! | `surface.rs` | [`Surface`]: the widget, its exact pixel size, letterbox mapping, display resizing |
//! | `adapt.rs` | when a late stream gets a smaller picture, and when the bigger one comes back |
//! | `meter.rs` | the optional line of numbers over the picture |
//! | `input.rs` | pointer, touch, touchpad, keyboard, IME, paste |
//! | `game.rs` | [`Game`]: game mode, per app too, and its hint over the picture |
//! | `pointer_lock.rs` | the locked pointer on Wayland |
//! | `gamepad.rs` | controllers of this computer |
//! | `locks.rs`, `layout.rs` | Caps and Num Lock in step with the phone; does its keyboard layout fit |
//! | `touchpad.rs` | swipes, Back from the edge, whole-pixel scrolling |
//! | `host.rs` | what the app provides (routes, decoder, speaker, clipboard rules) |
//!
//! Rules: the target is the active phone's USB serial, else Conduit's verified bridge, as
//! `Scrcpy::stream_target` picks them. All sessions end when another phone becomes the active one.
//! Conduit's encrypted link syncs the clipboard; the engine does so only while that link is down and
//! Auto-Sync is on, so nothing loops. Logs hold state names, never texts, keys or names.

// The Mirror page and PC Mode adopt this API separately.
#![allow(dead_code)]

pub mod adapt;
mod double_click;
pub mod game;
mod gamepad;
pub(crate) mod host;
mod input;
pub mod layout;
mod locks;
pub mod meter;
mod pointer_lock;
mod session;
mod surface;
pub mod touchpad;

#[cfg(test)]
pub(crate) mod compositor;
#[cfg(test)]
mod game_tests;
#[cfg(test)]
pub(crate) use game_tests::in_child;
#[cfg(test)]
pub(crate) use session::flows as testing;

#[allow(unused_imports)] // API
pub use conduit_mirror::{SessionOptions, VirtualDisplayInfo};
#[allow(unused_imports)] // API
pub use game::{FrontApp, Game};
pub use host::Handed;
#[allow(unused_imports)] // API
pub use input::{ButtonAction, Input, InputOptions, KeyboardMode};
#[allow(unused_imports)] // API
pub use session::{sentence, Cause, Ended, PanelNews, Quality, Session, State, Stats};
#[allow(unused_imports)] // API
pub use surface::{Fit, Placement, Surface, SurfaceOptions};

use crate::client::HubEvent;
use crate::ui::Ctx;
use conduit_mirror::VideoCodec;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

thread_local! {
    static SESSIONS: RefCell<Vec<Weak<Session>>> = const { RefCell::new(Vec::new()) };
    static WIRED: Cell<bool> = const { Cell::new(false) };
}

fn sessions() -> Vec<Rc<Session>> {
    SESSIONS.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|w| w.strong_count() > 0);
        s.iter().filter_map(Weak::upgrade).collect()
    })
}

pub(crate) fn register(s: &Rc<Session>) {
    SESSIONS.with(|list| list.borrow_mut().push(Rc::downgrade(s)));
}

/// Phone switches and new routes reach every session.
fn wire(ctx: &Ctx) {
    if WIRED.with(|w| w.replace(true)) {
        return;
    }
    ctx.hub.subscribe(|ev| {
        if let HubEvent::PhoneChanged = ev {
            phone_changed();
        }
    });
    crate::scrcpy_ui::get(ctx).changed.add(routes_changed);
}

pub(crate) fn phone_changed() {
    for s in sessions() {
        s.phone_changed();
    }
}

fn routes_changed() {
    for s in sessions() {
        s.routes_changed();
    }
}

impl Session {
    /// An idle session for the active phone. One per view; dropping it ends whatever runs.
    pub fn new(ctx: &Ctx) -> Rc<Session> {
        wire(ctx);
        // The search for a decoder takes a moment the first time.
        crate::video::prewarm();
        let s = Session::with_host(Rc::new(host::AppHost(ctx.clone())));
        register(&s);
        s
    }

    /// A session with a fake phone that plays `clips` (the first one; the others on rotation) without
    /// adb, network or sound, for screenshots and previews. Callers must label it as a sample. `None`
    /// unless built for tests or with the cargo feature `demo`.
    pub fn demo(runtime: tokio::runtime::Handle, clips: &[DemoClip], options: SessionOptions) -> Option<Rc<Session>> {
        #[cfg(any(test, feature = "demo"))]
        return demo::start(runtime, clips, options);
        #[cfg(not(any(test, feature = "demo")))]
        {
            let _ = (runtime, clips, options);
            None
        }
    }
}

/// An Annex B file (`.h264` or `.h265`) with its real picture size.
#[derive(Debug, Clone)]
pub struct DemoClip {
    pub path: PathBuf,
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
}

/// What the running sessions do with the phone's sound.
/// Android's own encoder, when the video chip of the phone in use is known not to work. For scrcpy's own windows,
/// which share what the picture in the app learned.
pub fn software_encoder(ctx: &Ctx) -> Option<String> {
    host::Host::software_encoder(&host::AppHost(ctx.clone()))
}

pub fn set_software_encoder(ctx: &Ctx, name: Option<&str>) {
    host::Host::set_software_encoder(&host::AppHost(ctx.clone()), name);
}

pub fn sound_uses() -> Vec<crate::features::phone_sound::SoundUse> {
    sessions().iter().map(|s| s.sound_use()).collect()
}

/// (an embedded session runs, one runs over the Wi-Fi bridge): keeps the bridge armed and its route held.
pub fn activity() -> (bool, bool) {
    sessions().iter().map(|s| s.activity()).fold((false, false), |a, b| (a.0 || b.0, a.1 || b.1))
}

/// The active phone is about to change. Its sessions end; the future resolves when they have left the
/// phone, so its bridge can be closed. A PC Mode display waits a few seconds for its owner's
/// [`Session::stop`]. `None`: nothing was running.
pub fn leave_phone() -> Option<impl Future<Output = ()> + 'static> {
    let running: Vec<Rc<Session>> = sessions().into_iter().filter(|s| s.activity().0).collect();
    if running.is_empty() {
        return None;
    }
    for s in &running {
        s.phone_changed();
    }
    Some(async move {
        for s in running {
            s.left().await;
        }
    })
}

/// Ends every session for the app's shutdown. The future needs the tokio runtime, not the main loop.
pub fn stop_for_quit() -> impl Future<Output = ()> + Send + 'static {
    let stops: Vec<_> = sessions().iter().map(|s| s.stop_for_quit()).collect();
    async move {
        futures_util::future::join_all(stops).await;
    }
}

#[cfg(any(test, feature = "demo"))]
mod demo {
    use super::host::{Host, Route};
    use super::{DemoClip, Session, SessionOptions};
    use conduit_mirror::testing::{Clip, FakeConfig, FakePhone};
    use conduit_mirror::AudioChoice;
    use gtk::glib;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    struct DemoHost {
        runtime: tokio::runtime::Handle,
        phone: RefCell<Option<FakePhone>>,
    }

    impl Host for DemoHost {
        fn runtime(&self) -> tokio::runtime::Handle {
            self.runtime.clone()
        }

        fn scrcpy(&self) -> Option<PathBuf> {
            self.phone.borrow().as_ref().map(FakePhone::scrcpy)
        }

        fn routes(&self) -> Vec<Route> {
            self.phone.borrow().iter().map(|p| Route { adb: p.adb(), serial: p.serial() }).collect()
        }

        fn blocker(&self) -> Option<String> {
            None
        }
    }

    pub(super) fn start(
        runtime: tokio::runtime::Handle,
        clips: &[DemoClip],
        mut options: SessionOptions,
    ) -> Option<Rc<Session>> {
        let clips: Vec<Clip> =
            clips.iter().map(|c| Clip::file(&c.path, c.codec, c.width, c.height)).collect::<Result<_, _>>().ok()?;
        options.video_codec = clips.first()?.codec;
        options.audio = AudioChoice::Off;
        let host = Rc::new(DemoHost { runtime: runtime.clone(), phone: RefCell::new(None) });
        let session = Session::with_host(host.clone());
        let ready = runtime.spawn(FakePhone::start(FakeConfig { clips, ..FakeConfig::default() }));
        let weak = Rc::downgrade(&session);
        glib::spawn_future_local(async move {
            let Ok(Ok(phone)) = ready.await else { return };
            *host.phone.borrow_mut() = Some(phone);
            if let Some(s) = weak.upgrade() {
                s.start(options);
            }
        });
        Some(session)
    }
}
