//! Holds the desktop's pointer in place and sends its movement to the phone's virtual mouse, for game
//! mode. Wayland only: `zwp_pointer_constraints_v1` locks the pointer on GTK's own window and
//! `zwp_relative_pointer_v1` reports how the mouse moves meanwhile.
//!
//! ```text
//! main thread:  PointerLock::start ─ requests on GTK's connection ─> thread "game-mouse"
//! game-mouse:   motion, buttons, wheel ─> MirrorControl::hid_mouse   (never waits for GTK or a frame)
//! ```
//!
//! **The pointer never stays locked.** The thread lets go when it is told to, when the desktop ends the
//! lock, when the phone's connection is over, when GTK's main loop stops answering ([`STALLED`]) and when
//! it panics. A crash of the whole app closes the Wayland connection, which ends the lock too. One lock
//! exists at a time: a second one on the same window would be a protocol error, which closes the app.

use super::surface::Placement;
use conduit_mirror::control::button;
use conduit_mirror::MirrorControl;
use gdk_wayland::prelude::*;
use gtk::gdk;
use rustix::event::{poll, PollFd, PollFlags};
use std::cell::RefCell;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_pointer, wl_registry, wl_seat};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::pointer_constraints::zv1::client::zwp_locked_pointer_v1::{self, ZwpLockedPointerV1};
use wayland_protocols::wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::{
    Lifetime, ZwpPointerConstraintsV1,
};
use wayland_protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1;
use wayland_protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_v1::{self, ZwpRelativePointerV1};

/// The desktop locks only while the pointer is over the window; after this long it won't.
const LOCK_WAIT: Duration = Duration::from_millis(1500);
/// GTK's main loop counts as stuck after this long without [`PointerLock::beat`].
const STALLED: Duration = Duration::from_secs(3);
/// How often the thread looks at the two limits above when nothing happens.
const LOOK: Duration = Duration::from_millis(250);
/// Movement of two fingers on a touchpad that counts as one notch of a wheel, in logical pixels.
const PIXELS_PER_NOTCH: f64 = 40.0;
/// What a compositor without high resolution events sends for one notch.
const AXIS_PER_NOTCH: f64 = 15.0;

/// Why the pointer is free again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The desktop never locked it.
    Refused,
    /// The desktop took it back (another window, a lock screen).
    Desktop,
    /// The connection to the phone is over.
    PhoneGone,
    /// The app did not answer.
    Stalled,
    /// The Wayland connection failed.
    Broken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Locked,
    Ended(End),
}

/// Why this desktop can't do it, ready to show.
pub fn missing(display: &gdk::Display) -> Option<&'static str> {
    let Some(d) = display.downcast_ref::<gdk_wayland::WaylandDisplay>() else {
        return Some("Game mode needs a Wayland session: this one can't lock the mouse pointer for an app.");
    };
    let has = |name| d.query_registry(name);
    (!has("zwp_pointer_constraints_v1") || !has("zwp_relative_pointer_manager_v1"))
        .then_some("This desktop can't lock the mouse pointer for an app.")
}

struct Globals {
    connection: Connection,
    seat: wl_seat::WlSeat,
    constraints: ZwpPointerConstraintsV1,
    relative: ZwpRelativePointerManagerV1,
    /// Keeps the registry's events somewhere.
    _queue: EventQueue<Listed>,
}

struct Listed;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Listed {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(Listed: ignore wl_seat::WlSeat);
delegate_noop!(Listed: ZwpPointerConstraintsV1);
delegate_noop!(Listed: ZwpRelativePointerManagerV1);

thread_local! {
    /// Bound once per process and display.
    static GLOBALS: RefCell<Option<(gdk::Display, Globals)>> = const { RefCell::new(None) };
}

/// A lock exists or is being given back.
static BUSY: AtomicBool = AtomicBool::new(false);

fn bind(display: &gdk::Display) -> Option<Globals> {
    let connection = Connection::from_backend(
        display.downcast_ref::<gdk_wayland::WaylandDisplay>()?.wl_display()?.backend().upgrade()?,
    );
    let (globals, queue) = registry_queue_init::<Listed>(&connection).ok()?;
    let qh = queue.handle();
    Some(Globals {
        // Version 8 has the high resolution wheel.
        seat: globals.bind(&qh, 1..=8, ()).ok()?,
        constraints: globals.bind(&qh, 1..=1, ()).ok()?,
        relative: globals.bind(&qh, 1..=1, ()).ok()?,
        connection,
        _queue: queue,
    })
}

/// The objects of one lock. Dropping them gives the pointer back, also when the thread panics.
struct Objects {
    connection: Connection,
    pointer: wl_pointer::WlPointer,
    relative: ZwpRelativePointerV1,
    locked: ZwpLockedPointerV1,
}

impl Drop for Objects {
    fn drop(&mut self) {
        self.locked.destroy();
        self.relative.destroy();
        if self.pointer.version() >= wl_pointer::REQ_RELEASE_SINCE {
            self.pointer.release();
        }
        let _ = self.connection.flush();
        BUSY.store(false, Ordering::Release);
    }
}

/// Wheel movement of one `wl_pointer.frame`, in Wayland's sense: down and right are positive.
#[derive(Default)]
struct Wheel {
    /// (across, down) in 120ths of a notch.
    fine: Option<(i32, i32)>,
    coarse: (f64, f64),
    fingers: bool,
}

impl Wheel {
    /// Notches in Android's sense: up and right are positive.
    fn notches(&mut self) -> Option<(f32, f32)> {
        let w = std::mem::take(self);
        let (h, v) = match w.fine {
            Some((h, v)) => (f64::from(h) / 120.0, f64::from(v) / 120.0),
            None => {
                let per = if w.fingers { PIXELS_PER_NOTCH } else { AXIS_PER_NOTCH };
                (w.coarse.0 / per, w.coarse.1 / per)
            }
        };
        (h != 0.0 || v != 0.0).then_some((h as f32, -v as f32))
    }
}

/// `linux/input-event-codes.h` to Android's button bits.
fn button_bit(code: u32) -> Option<u32> {
    Some(match code {
        0x110 => button::PRIMARY,
        0x111 => button::SECONDARY,
        0x112 => button::TERTIARY,
        // Side and Back, Extra and Forward: mice use either name.
        0x113 | 0x116 => button::BACK,
        0x114 | 0x115 => button::FORWARD,
        _ => return None,
    })
}

struct Mouse {
    control: MirrorControl,
    raw: bool,
    turn: Arc<AtomicU16>,
    locked: bool,
    ended: Option<End>,
    held: u32,
    wheel: Wheel,
}

impl Mouse {
    fn scroll(&mut self) {
        if let Some((h, v)) = self.wheel.notches().filter(|_| self.locked) {
            self.control.hid_mouse(0.0, 0.0, self.held, h, v);
        }
    }
}

impl Dispatch<ZwpLockedPointerV1, ()> for Mouse {
    fn event(
        m: &mut Self,
        _: &ZwpLockedPointerV1,
        e: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            zwp_locked_pointer_v1::Event::Locked => m.locked = true,
            zwp_locked_pointer_v1::Event::Unlocked => {
                m.locked = false;
                m.ended = Some(End::Desktop);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for Mouse {
    fn event(
        m: &mut Self,
        _: &ZwpRelativePointerV1,
        e: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, dx_unaccel, dy_unaccel, .. } = e {
            if m.locked {
                let (dx, dy) = if m.raw { (dx_unaccel, dy_unaccel) } else { (dx, dy) };
                let p = Placement { turn: m.turn.load(Ordering::Relaxed), ..Placement::default() };
                let (dx, dy) = p.unturned_delta(dx, dy);
                m.control.hid_mouse(dx as f32, dy as f32, m.held, 0.0, 0.0);
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Mouse {
    fn event(
        m: &mut Self,
        pointer: &wl_pointer::WlPointer,
        e: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::{Axis, AxisSource, ButtonState, Event as E};
        let across = |axis: WEnum<Axis>| axis == WEnum::Value(Axis::HorizontalScroll);
        match e {
            E::Button { button, state, .. } if m.locked => {
                let Some(bit) = button_bit(button) else { return };
                let held = if state == WEnum::Value(ButtonState::Pressed) { m.held | bit } else { m.held & !bit };
                // A release of something pressed before the lock changes nothing.
                if held != m.held {
                    m.held = held;
                    m.control.hid_mouse(0.0, 0.0, held, 0.0, 0.0);
                }
            }
            E::AxisSource { axis_source } => {
                m.wheel.fingers =
                    matches!(axis_source, WEnum::Value(AxisSource::Finger) | WEnum::Value(AxisSource::Continuous));
            }
            E::AxisValue120 { axis, value120 } => {
                let (h, v) = m.wheel.fine.get_or_insert_default();
                *(if across(axis) { h } else { v }) += value120;
            }
            E::Axis { axis, value, .. } => {
                let (h, v) = &mut m.wheel.coarse;
                *(if across(axis) { h } else { v }) += value;
                if pointer.version() < 5 {
                    // No frames yet in that version.
                    m.scroll();
                }
            }
            E::Frame => m.scroll(),
            _ => {}
        }
    }
}

/// A full or empty socket is not: the next turn goes on.
fn is_fatal(e: WaylandError) -> bool {
    !matches!(e, WaylandError::Io(e) if e.kind() == std::io::ErrorKind::WouldBlock)
}

fn run(
    mut queue: EventQueue<Mouse>,
    mouse: &mut Mouse,
    wake: &UnixStream,
    beat: &AtomicU64,
    tell: &impl Fn(Event),
) -> Option<End> {
    let began = Instant::now();
    let (mut told, mut last, mut seen) = (false, beat.load(Ordering::Relaxed), began);
    loop {
        if queue.dispatch_pending(mouse).is_err() || queue.flush().is_err_and(is_fatal) {
            return Some(End::Broken);
        }
        if mouse.ended.is_some() {
            return mouse.ended;
        }
        if mouse.locked && !told {
            told = true;
            tell(Event::Locked);
        }
        if mouse.control.is_over() {
            return Some(End::PhoneGone);
        }
        let now = Instant::now();
        let b = beat.load(Ordering::Relaxed);
        if b != last {
            (last, seen) = (b, now);
        }
        if now.duration_since(seen) > STALLED {
            return Some(End::Stalled);
        }
        if !mouse.locked && now.duration_since(began) > LOCK_WAIT {
            return Some(End::Refused);
        }
        let Some(guard) = queue.prepare_read() else { continue };
        let fd = guard.connection_fd();
        let mut fds = [PollFd::new(&fd, PollFlags::IN), PollFd::new(wake, PollFlags::IN)];
        let limit = rustix::event::Timespec { tv_sec: 0, tv_nsec: LOOK.subsec_nanos().into() };
        let polled = poll(&mut fds, Some(&limit));
        let (events, woken) = (fds[0].revents(), !fds[1].revents().is_empty());
        match polled {
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return Some(End::Broken),
            Ok(_) if woken => return None,
            Ok(_) if !events.is_empty() => {
                // The display may have been read by GTK meanwhile: then there is nothing to do.
                if guard.read().is_err_and(is_fatal) {
                    return Some(End::Broken);
                }
            }
            Ok(_) => {}
        }
    }
}

/// A lock asked for or held. Dropping it frees the pointer.
pub struct PointerLock {
    wake: UnixStream,
    beat: Arc<AtomicU64>,
    turn: Arc<AtomicU16>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl PointerLock {
    /// Asks the desktop to lock the pointer on `surface` and sends the mouse to `control`, whose mouse
    /// must be attached. `raw`: movement as the mouse reports it, without the desktop's acceleration.
    /// `tell` runs on the lock's own thread. After [`Event::Ended`] the pointer is free.
    pub fn start(
        surface: &gdk::Surface,
        control: MirrorControl,
        raw: bool,
        tell: impl Fn(Event) + Send + 'static,
    ) -> Result<PointerLock, &'static str> {
        const FAILED: &str = "The mouse pointer could not be locked.";
        let display = surface.display();
        if let Some(why) = missing(&display) {
            return Err(why);
        }
        if BUSY.swap(true, Ordering::Acquire) {
            return Err("The mouse pointer is already locked.");
        }
        let made = GLOBALS.with(|g| {
            let mut g = g.borrow_mut();
            if g.as_ref().is_none_or(|(d, _)| *d != display) {
                *g = bind(&display).map(|b| (display.clone(), b));
            }
            let (_, g) = g.as_ref()?;
            let target = surface.downcast_ref::<gdk_wayland::WaylandSurface>()?.wl_surface()?;
            let queue = g.connection.new_event_queue::<Mouse>();
            let qh = queue.handle();
            let pointer = g.seat.get_pointer(&qh, ());
            let relative = g.relative.get_relative_pointer(&pointer, &qh, ());
            let locked = g.constraints.lock_pointer(&target, &pointer, None, Lifetime::Oneshot, &qh, ());
            Some((queue, Objects { connection: g.connection.clone(), pointer, relative, locked }))
        });
        let Some((queue, objects)) = made else {
            BUSY.store(false, Ordering::Release);
            return Err(FAILED);
        };
        // From here on dropping `objects` gives the pointer back.
        let (ours, theirs) = UnixStream::pair().map_err(|_| FAILED)?;
        let beat = Arc::new(AtomicU64::new(0));
        let turn = Arc::new(AtomicU16::new(0));
        let (seen, turned) = (Arc::clone(&beat), Arc::clone(&turn));
        let thread = std::thread::Builder::new().name("game-mouse".into()).spawn(move || {
            let wheel = Wheel::default();
            let mut mouse = Mouse { control, raw, turn: turned, locked: false, ended: None, held: 0, wheel };
            let end = run(queue, &mut mouse, &theirs, &seen, &tell);
            if mouse.held != 0 {
                mouse.control.hid_mouse(0.0, 0.0, 0, 0.0, 0.0);
            }
            drop(objects);
            if let Some(end) = end {
                tell(Event::Ended(end));
            }
        });
        Ok(PointerLock { wake: ours, beat, turn, thread: Some(thread.map_err(|_| FAILED)?) })
    }

    /// The main loop is alive. Call it at least once a second. `turn`: how far the view turned the picture
    /// ([`Placement::turn`]), for the direction of movement.
    pub fn beat(&self, turn: u16) {
        self.turn.store(turn, Ordering::Relaxed);
        self.beat.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for PointerLock {
    fn drop(&mut self) {
        let _ = (&self.wake).write_all(&[1]);
        // The thread is asleep or handles one event: this takes well under a millisecond, and afterwards
        // the pointer is free and nothing moves on the phone any more.
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_and_wheel() {
        let all = [0x110, 0x111, 0x112, 0x113, 0x114, 0x115, 0x116, 0x117].map(button_bit);
        assert_eq!(all, [Some(1), Some(2), Some(4), Some(8), Some(16), Some(16), Some(8), None]);
        // A high resolution wheel: a quarter notch down. `axis` comes along and must not count twice.
        let mut w = Wheel { fine: Some((0, 30)), coarse: (0.0, 3.75), fingers: false };
        assert_eq!(w.notches(), Some((0.0, -0.25)));
        assert_eq!(w.notches(), None, "once");
        let mut w = Wheel { coarse: (15.0, -30.0), ..Wheel::default() };
        assert_eq!(w.notches(), Some((1.0, 2.0)));
        let mut w = Wheel { coarse: (0.0, 20.0), fingers: true, ..Wheel::default() };
        assert_eq!(w.notches(), Some((0.0, -0.5)));
    }
}
