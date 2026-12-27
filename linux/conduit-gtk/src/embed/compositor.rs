//! A Wayland compositor of a few hundred lines for the tests of game mode: one seat, no output on any
//! screen. It locks pointers like a real one and lets a test move the mouse and press keys.

// Empty bodies of the macros below.
#![allow(clippy::no_effect)]

use rustix::event::{poll, PollFd, PollFlags};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use wayland_protocols::wp::pointer_constraints::zv1::server::{
    zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use wayland_protocols::wp::relative_pointer::zv1::server::{
    zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use wayland_protocols::xdg::shell::server::{xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_server::backend::ClientData;
use wayland_server::protocol::*;
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New, Resource,
};

pub enum Do {
    /// Keyboard and pointer enter the window.
    Focus(bool),
    /// evdev code, down, modifiers afterwards (X11 bits).
    Key(u32, bool, u32),
    Button(u32, bool),
    /// The free pointer moves to a place in the window.
    Point(f64, f64),
    /// Relative motion: accelerated and as the mouse reports it.
    Move((f64, f64), (f64, f64)),
    /// 120ths of a notch down.
    Wheel(i32),
    /// Touches the window with a finger, then lifts it.
    Touch,
    /// The compositor takes a lock back.
    Unlock,
    /// Locks are ignored from now on.
    Refuse(bool),
}

#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub windows: usize,
    /// Locks that hold now, and all there ever were.
    pub locked: usize,
    pub locks: usize,
    /// Lock objects that were not destroyed yet.
    pub alive: usize,
    pub hidden_cursor: bool,
}

pub struct Compositor {
    send: mpsc::Sender<(Do, mpsc::Sender<Instant>)>,
    wake: UnixStream,
    seen: Arc<Mutex<Seen>>,
}

impl Compositor {
    pub fn start(socket: &Path) -> Compositor {
        let listener = ListeningSocket::bind_absolute(socket.into()).expect("socket");
        let (send, todo) = mpsc::channel();
        let (wake, woken) = UnixStream::pair().expect("pair");
        woken.set_nonblocking(true).expect("nonblocking");
        let seen: Arc<Mutex<Seen>> = Arc::default();
        let s = State { seen: Arc::clone(&seen), ..State::default() };
        std::thread::spawn(move || run(listener, s, &todo, woken));
        Compositor { send, wake, seen }
    }

    /// Does it and says when it was sent to the app.
    pub fn act(&self, d: Do) -> Instant {
        let (tx, rx) = mpsc::channel();
        self.send.send((d, tx)).expect("compositor");
        (&self.wake).write_all(&[1]).expect("wake");
        rx.recv_timeout(Duration::from_secs(5)).expect("answer")
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().expect("lock").clone()
    }
}

#[derive(Default)]
struct State {
    seen: Arc<Mutex<Seen>>,
    /// The window.
    surface: Option<wl_surface::WlSurface>,
    /// What was made last: a window, or a tooltip.
    newest: Option<wl_surface::WlSurface>,
    tooltip: Option<xdg_surface::XdgSurface>,
    pointers: Vec<wl_pointer::WlPointer>,
    keyboards: Vec<wl_keyboard::WlKeyboard>,
    touches: Vec<wl_touch::WlTouch>,
    relatives: Vec<zwp_relative_pointer_v1::ZwpRelativePointerV1>,
    lock: Option<(zwp_locked_pointer_v1::ZwpLockedPointerV1, wl_surface::WlSurface, bool)>,
    focused: bool,
    refuse: bool,
    buffer: Option<wl_buffer::WlBuffer>,
    cursor: Option<wl_surface::WlSurface>,
    frames: Vec<wl_callback::WlCallback>,
    serial: u32,
    start: Option<Instant>,
}

struct Nobody;
impl ClientData for Nobody {}

fn run(listener: ListeningSocket, mut s: State, todo: &mpsc::Receiver<(Do, mpsc::Sender<Instant>)>, mut woken: UnixStream) {
    let mut display: Display<State> = Display::new().expect("display");
    let dh = display.handle();
    dh.create_global::<State, wl_compositor::WlCompositor, ()>(5, ());
    dh.create_global::<State, wl_subcompositor::WlSubcompositor, ()>(1, ());
    dh.create_global::<State, wl_shm::WlShm, ()>(1, ());
    dh.create_global::<State, wl_seat::WlSeat, ()>(8, ());
    dh.create_global::<State, wl_output::WlOutput, ()>(3, ());
    dh.create_global::<State, wl_data_device_manager::WlDataDeviceManager, ()>(3, ());
    dh.create_global::<State, xdg_wm_base::XdgWmBase, ()>(3, ());
    if std::env::var_os("TEST_NO_LOCKING").is_none() {
        dh.create_global::<State, zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, ()>(1, ());
        dh.create_global::<State, zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, ()>(1, ());
    }
    s.start = Some(Instant::now());
    loop {
        while let Ok(Some(stream)) = listener.accept() {
            display.handle().insert_client(stream, Arc::new(Nobody)).expect("client");
        }
        display.dispatch_clients(&mut s).expect("dispatch");
        while let Ok((d, tx)) = todo.try_recv() {
            let now = Instant::now();
            s.act(d);
            display.flush_clients().expect("flush");
            let _ = tx.send(now);
        }
        // 60 pictures per second would do; the tests need no pacing.
        let ms = s.ms();
        for f in s.frames.drain(..) {
            f.done(ms);
        }
        display.flush_clients().expect("flush");
        let fd = display.backend().poll_fd();
        let mut fds = [
            PollFd::new(&fd, PollFlags::IN),
            PollFd::new(&listener, PollFlags::IN),
            PollFd::new(&woken, PollFlags::IN),
        ];
        let _ = poll(&mut fds, None);
        let _ = woken.read(&mut [0; 64]);
    }
}

impl State {
    fn ms(&self) -> u32 {
        self.start.map_or(0, |s| s.elapsed().as_millis() as u32)
    }

    fn serial(&mut self) -> u32 {
        self.serial += 1;
        self.serial
    }

    fn see(&self, f: impl FnOnce(&mut Seen)) {
        f(&mut self.seen.lock().expect("lock"));
    }

    fn enter(&mut self, p: &wl_pointer::WlPointer) {
        let serial = self.serial();
        if let Some(s) = self.surface.clone().filter(|_| self.focused) {
            p.enter(serial, &s, 100.0, 100.0);
            p.frame();
        }
    }

    fn try_lock(&mut self) {
        if let Some((l, _, on)) = &mut self.lock {
            if self.focused && !self.refuse && !*on {
                *on = true;
                l.locked();
                self.see(|s| {
                    s.locked += 1;
                    s.locks += 1;
                });
            }
        }
    }

    fn unlock(&mut self) {
        if let Some((l, _, on)) = &mut self.lock {
            if std::mem::take(on) {
                l.unlocked();
                self.see(|s| s.locked -= 1);
            }
        }
    }

    fn act(&mut self, d: Do) {
        let ms = self.ms();
        let serial = self.serial();
        self.pointers.retain(|p| p.is_alive());
        self.relatives.retain(|p| p.is_alive());
        match d {
            Do::Focus(on) => {
                let Some(s) = self.surface.clone() else { panic!("no window") };
                self.focused = on;
                for k in &self.keyboards {
                    if on {
                        k.enter(serial, &s, Vec::new());
                        k.modifiers(serial, 0, 0, 0, 0);
                    } else {
                        k.leave(serial, &s);
                    }
                }
                for p in self.pointers.clone() {
                    if on {
                        self.enter(&p);
                    } else {
                        p.leave(serial, &s);
                        p.frame();
                    }
                }
                if on {
                    self.try_lock();
                } else {
                    self.unlock();
                }
            }
            Do::Key(code, down, mods) => {
                use wl_keyboard::KeyState::{Pressed, Released};
                for k in &self.keyboards {
                    k.key(serial, ms, code, if down { Pressed } else { Released });
                    k.modifiers(serial, mods, 0, 0, 0);
                }
            }
            Do::Button(code, down) => {
                use wl_pointer::ButtonState::{Pressed, Released};
                for p in &self.pointers {
                    p.button(serial, ms, code, if down { Pressed } else { Released });
                    p.frame();
                }
            }
            Do::Point(x, y) => {
                for p in &self.pointers {
                    p.motion(ms, x, y);
                    p.frame();
                }
            }
            Do::Move(a, raw) => {
                for r in &self.relatives {
                    r.relative_motion(0, ms * 1000, a.0, a.1, raw.0, raw.1);
                }
                for p in &self.pointers {
                    p.frame();
                }
            }
            Do::Wheel(v) => {
                for p in &self.pointers {
                    p.axis_source(wl_pointer::AxisSource::Wheel);
                    p.axis_value120(wl_pointer::Axis::VerticalScroll, v);
                    p.axis(ms, wl_pointer::Axis::VerticalScroll, f64::from(v) / 8.0);
                    p.frame();
                }
            }
            Do::Touch => {
                let Some(s) = self.surface.clone() else { panic!("no window") };
                for t in &self.touches {
                    t.down(serial, ms, &s, 1, 50.0, 50.0);
                    t.frame();
                    t.motion(ms, 1, 60.0, 60.0);
                    t.frame();
                    t.up(serial, ms, 1);
                    t.frame();
                }
            }
            Do::Unlock => self.unlock(),
            Do::Refuse(on) => self.refuse = on,
        }
    }
}

macro_rules! global {
    ($t:ty, |$s:ident, $r:ident| $body:expr) => {
        impl GlobalDispatch<$t, ()> for State {
            fn bind(
                $s: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                new: New<$t>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                let $r = init.init(new, ());
                $body;
            }
        }
    };
}

macro_rules! requests {
    ($t:ty, |$s:ident, $me:ident, $r:ident, $init:ident| $body:expr) => {
        impl Dispatch<$t, ()> for State {
            fn request(
                $s: &mut Self,
                _: &Client,
                $me: &$t,
                $r: <$t as Resource>::Request,
                _: &(),
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) {
                $body;
            }
        }
    };
}

global!(wl_compositor::WlCompositor, |_s, _r| ());
global!(wl_subcompositor::WlSubcompositor, |_s, _r| ());
global!(wl_data_device_manager::WlDataDeviceManager, |_s, _r| ());
global!(xdg_wm_base::XdgWmBase, |_s, _r| ());
global!(zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, |_s, _r| ());
global!(zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, |_s, _r| ());
global!(wl_shm::WlShm, |_s, r| {
    r.format(wl_shm::Format::Argb8888);
    r.format(wl_shm::Format::Xrgb8888);
});
global!(wl_seat::WlSeat, |_s, r| {
    r.capabilities(wl_seat::Capability::Pointer | wl_seat::Capability::Keyboard | wl_seat::Capability::Touch);
    r.name("test".into());
});
global!(wl_output::WlOutput, |_s, r| {
    r.geometry(0, 0, 300, 200, wl_output::Subpixel::Unknown, "test".into(), "test".into(), wl_output::Transform::Normal);
    r.mode(wl_output::Mode::Current, 1280, 720, 60_000);
    r.scale(1);
    r.done();
});

requests!(wl_compositor::WlCompositor, |_s, _me, r, init| match r {
    wl_compositor::Request::CreateSurface { id } => {
        init.init(id, ());
    }
    wl_compositor::Request::CreateRegion { id } => {
        init.init(id, ());
    }
    _ => {}
});
requests!(wl_region::WlRegion, |_s, _me, _r, _i| ());
requests!(wl_subcompositor::WlSubcompositor, |_s, _me, r, init| {
    if let wl_subcompositor::Request::GetSubsurface { id, .. } = r {
        init.init(id, ());
    }
});
requests!(wl_subsurface::WlSubsurface, |_s, _me, _r, _i| ());
requests!(wl_surface::WlSurface, |s, me, r, init| match r {
    wl_surface::Request::Frame { callback } => {
        let c = init.init(callback, ());
        s.frames.push(c);
    }
    // Shown and done with at once.
    wl_surface::Request::Attach { buffer, .. } => {
        if s.cursor.as_ref() == Some(me) {
            s.see(|v| v.hidden_cursor = buffer.is_none());
        }
        s.buffer = buffer;
    }
    wl_surface::Request::Commit => {
        if let Some(b) = s.buffer.take() {
            b.release();
        }
    }
    _ => {}
});
requests!(wl_callback::WlCallback, |_s, _me, _r, _i| ());
requests!(wl_shm::WlShm, |_s, _me, r, init| {
    if let wl_shm::Request::CreatePool { id, .. } = r {
        init.init(id, ());
    }
});
requests!(wl_shm_pool::WlShmPool, |_s, _me, r, init| {
    if let wl_shm_pool::Request::CreateBuffer { id, .. } = r {
        init.init(id, ());
    }
});
requests!(wl_buffer::WlBuffer, |_s, _me, _r, _i| ());
requests!(wl_output::WlOutput, |_s, _me, _r, _i| ());
requests!(wl_data_device_manager::WlDataDeviceManager, |_s, _me, r, init| match r {
    wl_data_device_manager::Request::CreateDataSource { id } => {
        init.init(id, ());
    }
    wl_data_device_manager::Request::GetDataDevice { id, .. } => {
        init.init(id, ());
    }
    _ => {}
});
requests!(wl_data_source::WlDataSource, |_s, _me, _r, _i| ());
requests!(wl_data_device::WlDataDevice, |_s, _me, _r, _i| ());

requests!(wl_seat::WlSeat, |s, _me, r, init| match r {
    wl_seat::Request::GetPointer { id } => {
        let p = init.init(id, ());
        s.enter(&p);
        s.pointers.push(p);
    }
    wl_seat::Request::GetKeyboard { id } => {
        let k = init.init(id, ());
        k.repeat_info(40, 100);
        s.keyboards.push(k);
    }
    wl_seat::Request::GetTouch { id } => {
        let t = init.init(id, ());
        s.touches.push(t);
    }
    _ => {}
});
requests!(wl_pointer::WlPointer, |s, _me, r, _i| {
    if let wl_pointer::Request::SetCursor { surface, .. } = r {
        s.see(|v| v.hidden_cursor = surface.is_none());
        s.cursor = surface;
    }
});
requests!(wl_keyboard::WlKeyboard, |_s, _me, _r, _i| ());
requests!(wl_touch::WlTouch, |_s, _me, _r, _i| ());

requests!(xdg_wm_base::XdgWmBase, |s, _me, r, init| match r {
    xdg_wm_base::Request::GetXdgSurface { id, surface } => {
        init.init(id, ());
        s.newest = Some(surface);
    }
    xdg_wm_base::Request::CreatePositioner { id } => {
        init.init(id, ());
    }
    _ => {}
});
requests!(xdg_positioner::XdgPositioner, |_s, _me, _r, _i| ());
requests!(xdg_popup::XdgPopup, |s, me, r, _i| {
    if let xdg_popup::Request::Reposition { token, .. } = r {
        me.repositioned(token);
        me.configure(0, 0, 100, 30);
        if let Some(on) = s.tooltip.clone() {
            on.configure(s.serial());
        }
    }
});
requests!(xdg_surface::XdgSurface, |s, me, r, init| match r {
    xdg_surface::Request::GetToplevel { id } => {
        let t = init.init(id, ());
        s.surface = s.newest.take();
        let state = u32::from(xdg_toplevel::State::Activated).to_ne_bytes().to_vec();
        t.configure(640, 480, state);
        me.configure(s.serial());
        s.see(|v| v.windows += 1);
    }
    // GTK waits for the answer before it goes on.
    xdg_surface::Request::GetPopup { id, .. } => {
        let p = init.init(id, ());
        p.configure(0, 0, 100, 30);
        me.configure(s.serial());
        s.tooltip = Some(me.clone());
    }
    _ => {}
});
requests!(xdg_toplevel::XdgToplevel, |_s, _me, _r, _i| ());

requests!(zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, |s, me, r, init| match r {
    zwp_pointer_constraints_v1::Request::LockPointer { id, surface, .. } => {
        let l = init.init(id, ());
        if s.lock.as_ref().is_some_and(|(_, on, _)| *on == surface) {
            let code = zwp_pointer_constraints_v1::Error::AlreadyConstrained;
            return me.post_error(code, "two locks");
        }
        s.see(|v| v.alive += 1);
        s.lock = Some((l, surface, false));
        s.try_lock();
    }
    zwp_pointer_constraints_v1::Request::ConfinePointer { id, .. } => {
        init.init(id, ());
    }
    _ => {}
});
requests!(zwp_confined_pointer_v1::ZwpConfinedPointerV1, |_s, _me, _r, _i| ());
requests!(zwp_locked_pointer_v1::ZwpLockedPointerV1, |s, me, r, _i| {
    if let zwp_locked_pointer_v1::Request::Destroy = r {
        if let Some((_, _, on)) = s.lock.take_if(|(l, ..)| l == me) {
            s.see(|v| {
                v.alive -= 1;
                v.locked -= usize::from(on);
            });
        }
    }
});
requests!(zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, |s, _me, r, init| {
    if let zwp_relative_pointer_manager_v1::Request::GetRelativePointer { id, .. } = r {
        let p = init.init(id, ());
        s.relatives.push(p);
    }
});
requests!(zwp_relative_pointer_v1::ZwpRelativePointerV1, |_s, _me, _r, _i| ());
