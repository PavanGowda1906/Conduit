//! The input side: [`MirrorControl`] queues messages from any thread without blocking, and one writer task
//! sends them. Pointer motion that has not left yet is replaced by the newest position, so a slow link shows
//! the pointer where it is, not where it was; everything else keeps its order.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::Notify;
use tokio::time::Instant;
use zeroize::{Zeroize, Zeroizing};

use crate::control::{
    truncated, ControlMessage, CopyKey, KeyAction, PointerId, Position, TouchAction, TEXT_MAX_BYTES,
};
use crate::demux::VideoSize;
use crate::true_mouse::TrueMouse;
use crate::hid::{self, GamepadState, HidKeyboard, HidMouse, GAMEPAD_AXIS_BYTES, MAX_GAMEPADS};

/// Motion leaves at most this often. The first motion after a pause goes out at once; a faster mouse only
/// updates the waiting message. 4 ms is half a frame at 120 Hz.
const MOTION_INTERVAL: Duration = Duration::from_millis(4);
/// Above this many waiting messages new motion and scrolling are dropped.
const SOFT_LIMIT: usize = 256;
/// Above this many everything new is refused: the link is dead.
const HARD_LIMIT: usize = 4096;
/// A finger lifted this shortly before a size change may have been ignored by the server.
const RELEASE_GUARD: Duration = Duration::from_millis(750);

#[derive(Clone, Copy)]
struct Pointer {
    position: Position,
    /// Mouse buttons held; 0 for fingers.
    buttons: u32,
    /// When it was released; `None` while down.
    released: Option<Instant>,
}

#[derive(Default)]
struct State {
    messages: VecDeque<ControlMessage>,
    pointers: HashMap<PointerId, Pointer>,
    /// Pressed Android keycodes.
    keys: BTreeSet<u32>,
    keyboard: Option<HidKeyboard>,
    mouse: Option<HidMouse>,
    /// Attached controllers and what they reported last.
    gamepads: [Option<GamepadState>; MAX_GAMEPADS as usize],
    /// The picture's size. Known means the display exists on the phone, and only then are HID devices made:
    /// with the first one the server decides, for the whole session, which display they all belong to. It
    /// waits one second for a virtual display; after that every device acts on the phone's own screen.
    size: Option<VideoSize>,
    /// A lens is shown: it takes no input, and nothing else has a light.
    camera: bool,
    /// Nothing new is accepted; the writer sends the rest and ends.
    finishing: bool,
    closed: bool,
}

pub(crate) struct Shared {
    state: Mutex<State>,
    ready: Notify,
    sequence: AtomicU64,
    flex: bool,
    mouse: TrueMouse,
}

/// Sends input to the phone. Cheap to clone and usable from any thread; no call blocks. Each method returns
/// false when the message was not queued (the session is over, the link is stuck, or the call makes no sense
/// for this session).
#[derive(Clone)]
pub struct MirrorControl {
    shared: Arc<Shared>,
}

impl MirrorControl {
    /// `flex`: the session mirrors a flexible virtual display.
    #[cfg(test)]
    pub(crate) fn new(flex: bool) -> MirrorControl {
        MirrorControl::of(flex, false)
    }

    /// `flex`: a flexible virtual display. `camera`: a lens, which takes no input.
    pub(crate) fn of(flex: bool, camera: bool) -> MirrorControl {
        MirrorControl {
            shared: Arc::new(Shared {
                mouse: TrueMouse::default(),
                state: Mutex::new(State { camera, ..State::default() }),
                ready: Notify::new(),
                sequence: AtomicU64::new(1),
                flex,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Queues any message.
    pub fn send(&self, message: ControlMessage) -> bool {
        // The server ends the session on a resize of anything but a flexible display.
        if matches!(message, ControlMessage::ResizeDisplay { .. }) && !self.shared.flex {
            return false;
        }
        let queued = self.state().enqueue(message);
        if queued {
            self.shared.ready.notify_one();
        }
        queued
    }

    /// Switches the light of a running camera.
    pub fn camera_torch(&self, on: bool) -> bool {
        self.send(ControlMessage::CameraTorch(on))
    }

    /// The mouse goes to the phone as a true one, with its left button and with Ctrl and Shift.
    pub fn is_true_mouse(&self) -> bool {
        self.shared.mouse.is_on()
    }

    /// Android's meta state for the mouse events that follow.
    pub fn set_mouse_meta(&self, meta: u32) {
        self.shared.mouse.set_meta(meta);
    }

    /// The pointer left the picture, so nothing below it stays highlighted.
    pub fn mouse_leave(&self) {
        self.shared.mouse.leave();
    }

    pub(crate) fn true_mouse_queue(&self) -> &TrueMouse {
        &self.shared.mouse
    }

    /// A mouse button is down that was pressed through scrcpy.
    fn scrcpy_holds(&self) -> bool {
        self.state().pointers.get(&PointerId::MOUSE).is_some_and(|p| p.released.is_none())
    }

    /// One finger or mouse event. See [`Position`] for the size it must carry.
    pub fn touch(&self, action: TouchAction, pointer: PointerId, position: Position, pressure: f32) -> bool {
        self.send(ControlMessage::Touch { action, pointer, position, pressure, action_button: 0, buttons: 0 })
    }

    /// Mouse button press or release: `button` is the one that changed, `held` all buttons held afterwards.
    pub fn mouse_button(&self, down: bool, position: Position, button: u32, held: u32) -> bool {
        if let Some(sent) = self.shared.mouse.button(down, part(position), button, self.scrcpy_holds()) {
            return sent;
        }
        self.send(ControlMessage::Touch {
            action: if down { TouchAction::Down } else { TouchAction::Up },
            pointer: PointerId::MOUSE,
            position,
            pressure: if down { 1.0 } else { 0.0 },
            action_button: button,
            buttons: held,
        })
    }

    /// Mouse motion: a drag while buttons are held, hovering otherwise.
    pub fn mouse_move(&self, position: Position, held: u32) -> bool {
        if let Some(sent) = self.shared.mouse.motion(part(position), self.scrcpy_holds()) {
            return sent;
        }
        self.send(ControlMessage::Touch {
            action: if held == 0 { TouchAction::HoverMove } else { TouchAction::Move },
            pointer: PointerId::MOUSE,
            position,
            pressure: 1.0,
            action_button: 0,
            buttons: held,
        })
    }

    /// Scrolls by wheel notches; fractions from a touchpad are kept.
    pub fn scroll(&self, position: Position, h: f32, v: f32, held: u32) -> bool {
        if let Some(sent) = self.shared.mouse.scroll(part(position), (h, v), self.scrcpy_holds()) {
            return sent;
        }
        self.send(ControlMessage::Scroll { position, h, v, buttons: held })
    }

    pub fn key(&self, action: KeyAction, keycode: u32, repeat: u32, meta: u32) -> bool {
        self.send(ControlMessage::Key { action, keycode, repeat, meta })
    }

    /// Presses and releases a key.
    pub fn tap_key(&self, keycode: u32, meta: u32) -> bool {
        self.key(KeyAction::Down, keycode, 0, meta) && self.key(KeyAction::Up, keycode, 0, meta)
    }

    /// Types text the Android virtual keyboard has keys for. Use [`MirrorControl::paste`] for other scripts
    /// and emoji.
    pub fn type_text(&self, text: &str) -> bool {
        let mut rest = text;
        while !rest.is_empty() {
            let part = truncated(rest, TEXT_MAX_BYTES);
            if !self.send(ControlMessage::Text(Zeroizing::new(part.to_owned()))) {
                return false;
            }
            rest = &rest[part.len()..];
        }
        true
    }

    /// Puts `text` on the phone's clipboard and, with `paste`, presses Paste. Returns the sequence number
    /// [`crate::MirrorSink::clipboard_ack`] reports once it is applied.
    pub fn set_clipboard(&self, text: Zeroizing<String>, paste: bool) -> Option<u64> {
        let sequence = self.shared.sequence.fetch_add(1, Ordering::Relaxed);
        self.send(ControlMessage::SetClipboard { sequence, text, paste }).then_some(sequence)
    }

    /// Types any text by way of the clipboard.
    pub fn paste(&self, text: Zeroizing<String>) -> Option<u64> {
        self.set_clipboard(text, true)
    }

    /// Asks for the phone's clipboard, pressing Copy or Cut first if wanted.
    pub fn get_clipboard(&self, key: CopyKey) -> bool {
        self.send(ControlMessage::GetClipboard(key))
    }

    /// Asks a flexible virtual display to take this size. Only the newest waiting request is sent; the phone
    /// answers with [`crate::MirrorSink::video_size`] and may round it.
    pub fn resize_display(&self, width: u16, height: u16) -> bool {
        width > 0 && height > 0 && self.send(ControlMessage::ResizeDisplay { width, height })
    }

    /// Changes the state and lets the writer look at the queue.
    fn change<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let r = f(&mut self.state());
        self.shared.ready.notify_one();
        r
    }

    /// Attaches a virtual hardware keyboard to the phone. While attached, Android uses its own physical
    /// keyboard layout and hides the on-screen keyboard. Harmless when already attached.
    ///
    /// All virtual devices act on the display that is mirrored (a virtual one from Android 15 on), so they are
    /// made as soon as it exists.
    pub fn attach_keyboard(&self) -> bool {
        self.change(|st| {
            let ok = st.keyboard.is_some() || st.create(hid::keyboard_create);
            if ok && st.keyboard.is_none() {
                st.keyboard = Some(HidKeyboard::new());
            }
            ok && !st.closed
        })
    }

    pub fn detach_keyboard(&self) -> bool {
        self.change(|st| st.keyboard.take().is_some() && st.destroy(hid::KEYBOARD_ID))
    }

    /// A key of the attached hardware keyboard, by HID usage (see [`crate::keys::hid_usage`]).
    pub fn hid_key(&self, usage: u8, down: bool) -> bool {
        self.change(|st| {
            let Some(report) = st.keyboard.as_mut().and_then(|k| k.key(usage, down)) else { return false };
            st.report(hid::keyboard_input(report))
        })
    }

    /// Attaches a virtual mouse that moves the phone's own pointer. For capturing the desktop pointer; plain
    /// [`MirrorControl::mouse_move`] needs no device.
    pub fn attach_mouse(&self) -> bool {
        self.change(|st| {
            let ok = st.mouse.is_some() || st.create(hid::mouse_create);
            if ok && st.mouse.is_none() {
                st.mouse = Some(HidMouse::new());
            }
            ok && !st.closed
        })
    }

    pub fn detach_mouse(&self) -> bool {
        self.change(|st| st.mouse.take().is_some() && st.destroy(hid::MOUSE_ID))
    }

    /// Relative motion, buttons ([`crate::control::button`] bits held) and wheel notches of the attached mouse.
    /// Every event leaves at once; only while the link is busy does motion join the report that waits.
    pub fn hid_mouse(&self, dx: f32, dy: f32, held: u32, scroll_h: f32, scroll_v: f32) -> bool {
        self.change(|st| {
            let Some(mouse) = st.mouse.as_mut().filter(|_| st.size.is_some() && !st.closed) else { return false };
            if mouse.holds(held) {
                if st.messages.len() >= SOFT_LIMIT {
                    return false;
                }
                if let Some(ControlMessage::UhidInput { id: hid::MOUSE_ID, report }) = st.messages.back() {
                    if mouse.take_back(report) {
                        st.messages.pop_back();
                    }
                }
            }
            let reports = mouse.event(dx, dy, held, scroll_h, scroll_v);
            reports.into_iter().all(|r| st.enqueue(hid::mouse_input(r)))
        })
    }

    /// Attaches a controller; `slot` is below [`MAX_GAMEPADS`].
    pub fn attach_gamepad(&self, slot: u8) -> bool {
        self.change(|st| {
            let Some(now) = st.gamepads.get(usize::from(slot)) else { return false };
            if now.is_some() {
                return !st.closed;
            }
            let ok = st.create(|| hid::gamepad_create(slot));
            if ok {
                st.gamepads[usize::from(slot)] = Some(GamepadState::default());
            }
            ok
        })
    }

    pub fn detach_gamepad(&self, slot: u8) -> bool {
        self.change(|st| {
            st.gamepads.get_mut(usize::from(slot)).is_some_and(|g| g.take().is_some())
                && st.destroy(hid::GAMEPAD_ID + u16::from(slot))
        })
    }

    /// The new state of an attached controller. False when nothing changed, too.
    pub fn gamepad(&self, slot: u8, state: GamepadState) -> bool {
        self.change(|st| {
            let Some(Some(old)) = st.gamepads.get_mut(usize::from(slot)) else { return false };
            if std::mem::replace(old, state) == state {
                return false;
            }
            st.report(hid::gamepad_input(slot, &state))
        })
    }

    /// Nothing sent from now on can arrive: the session ended or is ending.
    pub fn is_over(&self) -> bool {
        let st = self.state();
        st.closed || st.finishing
    }

    /// Lifts every finger, button and key that is still down. Call it when the view loses focus or closes, so
    /// nothing stays pressed on the phone.
    pub fn release_all(&self) {
        self.shared.mouse.cancel();
        let mut st = self.state();
        for keycode in std::mem::take(&mut st.keys) {
            st.enqueue(ControlMessage::Key { action: KeyAction::Up, keycode, repeat: 0, meta: 0 });
        }
        let down: Vec<(PointerId, Pointer)> =
            st.pointers.iter().filter(|(_, p)| p.released.is_none()).map(|(id, p)| (*id, *p)).collect();
        for (pointer, p) in down {
            // A mouse reports each button on its own; a finger has none and is lifted once.
            let mut held = p.buttons;
            loop {
                // 0 when none is held: a shift by 32 has no result.
                let button = 1u32.checked_shl(held.trailing_zeros()).unwrap_or(0);
                held &= !button;
                st.enqueue(lift(pointer, p.position, button, held));
                if held == 0 {
                    break;
                }
            }
        }
        if let Some(report) = st.keyboard.as_mut().and_then(HidKeyboard::release_all) {
            st.report(hid::keyboard_input(report));
        }
        if let Some(report) = st.mouse.as_mut().and_then(HidMouse::release_all) {
            st.report(hid::mouse_input(report));
        }
        for slot in 0..MAX_GAMEPADS {
            let rest = GamepadState::default();
            if st.gamepads[usize::from(slot)].as_mut().is_some_and(|g| std::mem::replace(g, rest) != rest) {
                st.report(hid::gamepad_input(slot, &rest));
            }
        }
        drop(st);
        self.shared.ready.notify_one();
    }

    /// A point given as fractions of the picture (0.0 left or top, 1.0 right or bottom), stamped with the
    /// size the phone uses right now. Prefer it over building a [`Position`]: during a rotation the size of
    /// the frame on screen is already out of date, and the phone ignores events made for it. `None` before
    /// the first picture.
    pub fn position(&self, x: f64, y: f64) -> Option<Position> {
        let size = self.state().size?;
        let (width, height) = (u16::try_from(size.width).ok()?, u16::try_from(size.height).ok()?);
        let place = |f: f64, side: u16| {
            let max = f64::from(side.saturating_sub(1));
            // Clamped to 0..=65534 first; NaN becomes 0.
            (f * f64::from(side)).floor().clamp(0.0, max) as i32
        };
        Some(Position { x: place(x, width), y: place(y, height), width, height })
    }

    /// The picture's size as last reported by the phone.
    pub fn video_size(&self) -> Option<VideoSize> {
        self.state().size
    }

    /// The server ignores events made for the previous size. A finger lifted just before a rotation would
    /// then stay down for the phone, so it is lifted again at the matching place in the new size.
    pub(crate) fn size_changed(&self, size: VideoSize) {
        let now = Instant::now();
        let mut st = self.state();
        if st.size.replace(size).is_none() {
            st.display_is_there();
        }
        let (Ok(width), Ok(height)) = (u16::try_from(size.width), u16::try_from(size.height)) else { return };
        let stale: Vec<(PointerId, Position)> = st
            .pointers
            .iter()
            .filter(|(_, p)| p.released.is_some_and(|at| now.duration_since(at) < RELEASE_GUARD))
            .filter(|(_, p)| (p.position.width, p.position.height) != (width, height))
            .map(|(id, p)| (*id, scaled(p.position, width, height)))
            .collect();
        for (pointer, position) in stale {
            st.enqueue(lift(pointer, position, 0, 0));
        }
        drop(st);
        self.shared.ready.notify_one();
    }

    /// Refuses further messages and lets the writer end once the queue is empty.
    pub(crate) fn finish(&self) {
        self.shared.mouse.finish();
        self.state().finishing = true;
        self.shared.ready.notify_one();
    }

    pub(crate) fn close(&self) {
        self.shared.mouse.finish();
        let mut st = self.state();
        st.closed = true;
        st.messages.clear();
        drop(st);
        self.shared.ready.notify_one();
    }

    #[cfg(test)]
    fn waiting(&self) -> Vec<ControlMessage> {
        self.state().messages.iter().cloned().collect()
    }
}

fn lift(pointer: PointerId, position: Position, action_button: u32, buttons: u32) -> ControlMessage {
    ControlMessage::Touch { action: TouchAction::Up, pointer, position, pressure: 0.0, action_button, buttons }
}

fn scaled(p: Position, width: u16, height: u16) -> Position {
    let side = |v: i32, from: u16, to: u16| {
        let v = i64::from(v) * i64::from(to) / i64::from(from.max(1));
        i32::try_from(v.clamp(0, i64::from(to.saturating_sub(1)))).unwrap_or(0)
    };
    Position { x: side(p.x, p.width, width), y: side(p.y, p.height, height), width, height }
}

/// A position as parts of the picture.
fn part(p: Position) -> (f32, f32) {
    let side = |v: i32, of: u16| v as f32 / f32::from(of.max(1));
    (side(p.x, p.width), side(p.y, p.height))
}

impl State {
    /// Queues a device's creation, or leaves it to [`State::display_is_there`].
    fn create(&mut self, message: impl FnOnce() -> ControlMessage) -> bool {
        if self.size.is_none() {
            return !self.closed && !self.finishing && !self.camera;
        }
        self.enqueue(message())
    }

    fn destroy(&mut self, id: u16) -> bool {
        self.size.is_some() && self.enqueue(ControlMessage::UhidDestroy { id })
    }

    /// Queues a device's report. Before the device exists only its state is kept.
    fn report(&mut self, message: ControlMessage) -> bool {
        self.size.is_some() && self.enqueue(message)
    }

    /// Makes the devices that were attached early, with what is held on them.
    fn display_is_there(&mut self) {
        if let Some(report) = self.keyboard.as_ref().map(HidKeyboard::report) {
            self.enqueue(hid::keyboard_create());
            if report != [0; 8] {
                self.enqueue(hid::keyboard_input(report));
            }
        }
        if self.mouse.is_some() {
            self.enqueue(hid::mouse_create());
        }
        for slot in 0..MAX_GAMEPADS {
            if let Some(state) = self.gamepads[usize::from(slot)] {
                self.enqueue(hid::gamepad_create(slot));
                if state != GamepadState::default() {
                    self.enqueue(hid::gamepad_input(slot, &state));
                }
            }
        }
    }

    fn enqueue(&mut self, mut message: ControlMessage) -> bool {
        if self.closed || self.finishing || self.messages.len() >= HARD_LIMIT {
            return false;
        }
        // The server ends the session on a message its source has no use for.
        let fits = match message {
            ControlMessage::ResetVideo => true,
            ControlMessage::CameraTorch(_) => self.camera,
            _ => !self.camera,
        };
        if !fits {
            return false;
        }
        self.fit(&mut message);
        self.track(&message);
        if self.coalesce(&message) {
            return true;
        }
        let droppable = message.is_motion() || matches!(message, ControlMessage::Scroll { .. });
        if droppable && self.messages.len() >= SOFT_LIMIT {
            return false;
        }
        self.messages.push_back(message);
        true
    }

    /// Moves an event made for an earlier size to the matching place in the current one. The server
    /// would ignore it otherwise, and a finger or button held across a rotation would stay down.
    fn fit(&self, message: &mut ControlMessage) {
        let (ControlMessage::Touch { position, .. } | ControlMessage::Scroll { position, .. }) = message else {
            return;
        };
        let Some(size) = self.size else { return };
        let (Ok(width), Ok(height)) = (u16::try_from(size.width), u16::try_from(size.height)) else { return };
        if (position.width, position.height) != (width, height) {
            *position = scaled(*position, width, height);
        }
    }

    fn track(&mut self, message: &ControlMessage) {
        match message {
            ControlMessage::Touch { action, pointer, position, buttons, .. } => match action {
                TouchAction::Down => {
                    self.pointers.insert(*pointer, Pointer { position: *position, buttons: *buttons, released: None });
                }
                TouchAction::Move => {
                    if let Some(p) = self.pointers.get_mut(pointer) {
                        p.position = *position;
                    }
                }
                TouchAction::Up | TouchAction::Cancel => {
                    // A mouse with another button still held is still down.
                    let released = (*buttons == 0 || *action == TouchAction::Cancel).then(Instant::now);
                    if let Some(p) = self.pointers.get_mut(pointer) {
                        *p = Pointer { position: *position, buttons: *buttons, released };
                    }
                    // Touch screens hand out new ids for every contact; forget the old ones.
                    let now = Instant::now();
                    self.pointers.retain(|_, p| p.released.is_none_or(|at| now.duration_since(at) < RELEASE_GUARD));
                }
                TouchAction::HoverMove | TouchAction::HoverEnter | TouchAction::HoverExit => {}
            },
            ControlMessage::Key { action: KeyAction::Down, keycode, .. } => {
                self.keys.insert(*keycode);
            }
            ControlMessage::Key { action: KeyAction::Up, keycode, .. } => {
                self.keys.remove(keycode);
            }
            _ => {}
        }
    }

    /// Merges `new` into a message that has not left yet. True when nothing needs to be queued.
    fn coalesce(&mut self, new: &ControlMessage) -> bool {
        match new {
            // Several fingers move together: look back over the run of motion at the end of the queue.
            ControlMessage::Touch { action, pointer, buttons, .. } if new.is_motion() => {
                for waiting in self.messages.iter_mut().rev() {
                    if !waiting.is_motion() {
                        return false;
                    }
                    if let ControlMessage::Touch { action: a, pointer: p, buttons: b, .. } = waiting {
                        if p == pointer {
                            if a != action || b != buttons {
                                return false;
                            }
                            *waiting = new.clone();
                            return true;
                        }
                    }
                }
                false
            }
            ControlMessage::Scroll { position, h, v, buttons } => match self.messages.back_mut() {
                Some(ControlMessage::Scroll { position: p, h: h0, v: v0, buttons: b })
                    if b == buttons && (*h0 + h).abs() <= 16.0 && (*v0 + v).abs() <= 16.0 =>
                {
                    *p = *position;
                    *h0 += h;
                    *v0 += v;
                    true
                }
                _ => false,
            },
            // A controller's sticks and triggers: the newest position is enough while its buttons stay.
            ControlMessage::UhidInput { id, report } if *id >= hid::GAMEPAD_ID => match self.messages.back_mut() {
                Some(ControlMessage::UhidInput { id: i, report: waiting })
                    if i == id && waiting.get(GAMEPAD_AXIS_BYTES..) == report.get(GAMEPAD_AXIS_BYTES..) =>
                {
                    waiting.clone_from(report);
                    true
                }
                _ => false,
            },
            ControlMessage::ResetVideo => self.messages.contains(new),
            ControlMessage::ResizeDisplay { .. } => {
                self.messages.retain(|m| !matches!(m, ControlMessage::ResizeDisplay { .. }));
                false
            }
            _ => false,
        }
    }
}

/// Sends queued messages until the control finishes or closes (`Ok`) or the socket fails.
pub(crate) async fn write_messages<W: AsyncWrite + Unpin>(control: MirrorControl, mut socket: W) -> std::io::Result<()> {
    let mut buffer = Zeroizing::new(Vec::with_capacity(4096));
    let mut last_motion: Option<Instant> = None;
    loop {
        // Registered before looking at the queue, so a message queued in between is not missed.
        let ready = control.shared.ready.notified();
        let motion_only = {
            let st = control.state();
            if st.closed {
                return Ok(());
            }
            if st.messages.is_empty() {
                if st.finishing {
                    return Ok(());
                }
                None
            } else {
                Some(st.messages.iter().all(ControlMessage::is_motion))
            }
        };
        let Some(motion_only) = motion_only else {
            ready.await;
            continue;
        };
        if let Some(due) = last_motion.filter(|_| motion_only).map(|at| at + MOTION_INTERVAL) {
            if Instant::now() < due {
                // Anything that is not motion wakes this up early and takes the motion along.
                let _ = tokio::time::timeout_at(due, ready).await;
                if Instant::now() < due {
                    continue;
                }
            }
        }
        {
            let mut st = control.state();
            let needed: usize = st.messages.iter().map(ControlMessage::size_hint).sum();
            if buffer.capacity() < needed {
                // A fresh buffer instead of `reserve`: growing would leave an unwiped copy behind.
                buffer = Zeroizing::new(Vec::with_capacity(needed));
            }
            for m in st.messages.drain(..) {
                if m.is_motion() {
                    last_motion = Some(Instant::now());
                }
                m.encode_into(&mut buffer);
            }
        }
        let sent = socket.write_all(&buffer).await;
        buffer.zeroize();
        sent?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::button;
    use tokio::io::AsyncReadExt;

    const SIZE: VideoSize = VideoSize { width: 1000, height: 2000, client_resized: false };

    fn at(x: i32, y: i32) -> Position {
        Position { x, y, width: 1000, height: 2000 }
    }

    fn finger(action: TouchAction, n: u32, x: i32) -> ControlMessage {
        ControlMessage::Touch {
            action,
            pointer: PointerId::finger(n),
            position: at(x, 0),
            pressure: 1.0,
            action_button: 0,
            buttons: 0,
        }
    }

    #[test]
    fn waiting_motion_is_replaced_per_finger() {
        let c = MirrorControl::new(false);
        c.send(finger(TouchAction::Down, 1, 0));
        c.send(finger(TouchAction::Down, 2, 0));
        for x in 1..50 {
            assert!(c.send(finger(TouchAction::Move, 1, x)));
            assert!(c.send(finger(TouchAction::Move, 2, x + 100)));
        }
        c.send(finger(TouchAction::Up, 1, 49));
        // Motion after another event starts a new message: order between events is kept.
        c.send(finger(TouchAction::Move, 2, 7));
        assert_eq!(
            c.waiting(),
            [
                finger(TouchAction::Down, 1, 0),
                finger(TouchAction::Down, 2, 0),
                finger(TouchAction::Move, 1, 49),
                finger(TouchAction::Move, 2, 149),
                finger(TouchAction::Up, 1, 49),
                finger(TouchAction::Move, 2, 7),
            ]
        );
    }

    #[test]
    fn hover_and_drag_do_not_merge() {
        let c = MirrorControl::new(false);
        c.mouse_move(at(1, 1), 0);
        c.mouse_move(at(2, 2), 0);
        c.mouse_move(at(3, 3), button::PRIMARY);
        assert_eq!(c.waiting().len(), 2);
    }

    #[test]
    fn scrolling_adds_up() {
        let c = MirrorControl::new(false);
        for _ in 0..10 {
            c.scroll(at(5, 5), 0.0, 0.25, 0);
        }
        assert_eq!(c.waiting(), [ControlMessage::Scroll { position: at(5, 5), h: 0.0, v: 2.5, buttons: 0 }]);
        c.scroll(at(5, 5), 0.0, 15.0, 0);
        assert_eq!(c.waiting().len(), 2, "never past what one message can carry");
    }

    #[test]
    fn a_camera_takes_its_light_and_no_input() {
        assert!(!MirrorControl::new(false).camera_torch(true), "the phone's screen has no light");
        let c = MirrorControl::of(false, true);
        assert!(!c.tap_key(4, 0) && !c.scroll(at(5, 5), 0.0, 1.0, 0) && !c.type_text("x"));
        assert!(!c.attach_keyboard() && !c.attach_mouse() && !c.attach_gamepad(0));
        assert!(!c.send(ControlMessage::DisplayPower(false)));
        assert!(c.camera_torch(true) && c.send(ControlMessage::ResetVideo));
        assert_eq!(c.waiting(), [ControlMessage::CameraTorch(true), ControlMessage::ResetVideo]);
    }

    #[test]
    fn resize_only_for_flexible_displays() {
        assert!(!MirrorControl::new(false).resize_display(800, 600));
        let c = MirrorControl::new(true);
        c.resize_display(800, 600);
        c.tap_key(4, 0);
        c.resize_display(900, 600);
        assert!(!c.resize_display(0, 600));
        let w = c.waiting();
        assert_eq!(w.len(), 3);
        assert_eq!(w[2], ControlMessage::ResizeDisplay { width: 900, height: 600 });
    }

    #[test]
    fn full_queue_drops_motion_but_not_releases() {
        let c = MirrorControl::new(false);
        for n in 0..SOFT_LIMIT as u32 {
            assert!(c.key(KeyAction::Down, n, 0, 0));
        }
        assert!(!c.mouse_move(at(1, 1), 0));
        assert!(c.key(KeyAction::Up, 1, 0, 0));
        c.close();
        assert!(!c.key(KeyAction::Up, 2, 0, 0));
    }

    #[test]
    fn release_all_lifts_what_is_down() {
        let c = MirrorControl::new(false);
        c.key(KeyAction::Down, 59, 0, 0x41);
        c.tap_key(30, 0);
        c.send(finger(TouchAction::Down, 1, 5));
        c.send(finger(TouchAction::Down, 2, 6));
        c.send(finger(TouchAction::Up, 2, 6));
        c.size_changed(SIZE);
        assert!(c.attach_keyboard());
        assert!(c.hid_key(0x04, true));
        let before = c.waiting().len();
        c.release_all();
        let released = c.waiting().split_off(before);
        assert_eq!(released.len(), 3);
        assert_eq!(released[0], ControlMessage::Key { action: KeyAction::Up, keycode: 59, repeat: 0, meta: 0 });
        assert!(matches!(released[1], ControlMessage::Touch { action: TouchAction::Up, pointer: PointerId(1), .. }));
        assert!(matches!(&released[2], ControlMessage::UhidInput { report, .. } if report.iter().all(|b| *b == 0)));
        c.release_all();
        assert_eq!(c.waiting().len(), before + 3, "nothing left to lift");
    }

    /// (device, report) of what waits; a creation has no report.
    fn hid_messages(c: &MirrorControl) -> Vec<(u16, Vec<u8>)> {
        c.waiting()
            .iter()
            .map(|m| match m {
                ControlMessage::UhidCreate { id, .. } => (*id, Vec::new()),
                ControlMessage::UhidInput { id, report } => (*id, report.to_vec()),
                _ => panic!("not for a HID device"),
            })
            .collect()
    }

    #[test]
    fn devices_wait_for_the_display() {
        let c = MirrorControl::new(true);
        assert!(c.attach_keyboard() && c.attach_mouse() && c.attach_gamepad(1));
        c.hid_key(0x1a, true);
        c.hid_key(0x04, true);
        c.hid_key(0x04, false);
        assert!(!c.hid_mouse(5.0, 5.0, 1, 0.0, 0.0), "nowhere to go yet");
        assert!(c.waiting().is_empty(), "a device made now would belong to the phone's own screen for good");
        c.size_changed(SIZE);
        let w = [(1, vec![]), (1, vec![0, 0, 0x1a, 0, 0, 0, 0, 0]), (2, vec![]), (4, vec![])];
        assert_eq!(hid_messages(&c), w);
        c.size_changed(VideoSize { width: 500, ..SIZE });
        assert!(c.attach_keyboard() && c.attach_mouse());
        assert_eq!(c.waiting().len(), 4, "once");
        // Gone again before the display came: nothing was ever made.
        let c = MirrorControl::new(true);
        assert!(c.attach_mouse() && !c.detach_mouse());
        c.size_changed(SIZE);
        assert!(c.waiting().is_empty());
    }

    #[test]
    fn mouse_motion_adds_up_only_while_the_link_is_busy() {
        let c = MirrorControl::new(false);
        c.size_changed(SIZE);
        c.attach_mouse();
        for _ in 0..50 {
            c.hid_mouse(2.0, -1.0, 0, 0.0, 0.0);
        }
        c.hid_mouse(0.0, 0.0, 1, 0.0, 0.0);
        c.hid_mouse(3.0, 0.0, 1, 0.0, 0.0);
        c.hid_mouse(-3.0, 0.0, 1, 0.0, 0.0);
        c.hid_mouse(0.0, 0.0, 0, 0.0, 0.0);
        c.hid_mouse(0.0, 0.0, 0, 0.0, 1.0);
        let steps = [[0, 100, 0xce, 0, 0], [1, 0, 0, 0, 0], [0, 0, 0, 0, 0], [0, 0, 0, 1, 0]];
        assert_eq!(hid_messages(&c)[1..], steps.map(|r| (2, r.to_vec())), "nothing lost, clicks in order");
        // A link that is stuck: motion stops piling up, buttons don't.
        for n in 0..1000u32 {
            c.hid_mouse(127.0, 0.0, 0, 0.0, 0.0);
            if n == 999 {
                c.hid_mouse(0.0, 0.0, 2, 0.0, 0.0);
            }
        }
        let w = c.waiting().len();
        assert!(w <= SOFT_LIMIT + 40, "{w}");
        assert!(matches!(c.waiting().last(), Some(ControlMessage::UhidInput { report, .. }) if report[0] == 2));
    }

    #[test]
    fn sticks_skip_to_the_newest_position_and_buttons_stay_in_order() {
        let c = MirrorControl::new(false);
        c.size_changed(SIZE);
        assert!(!c.gamepad(0, GamepadState { buttons: 1, ..GamepadState::default() }), "not attached");
        assert!(c.attach_gamepad(0) && !c.attach_gamepad(MAX_GAMEPADS));
        let tilt = |x, buttons| GamepadState { left: (x, 0), buttons, ..GamepadState::default() };
        for x in 1..100 {
            assert!(c.gamepad(0, tilt(x, 0)));
        }
        c.gamepad(0, tilt(99, 1));
        assert!(!c.gamepad(0, tilt(99, 1)), "no change");
        c.release_all();
        let w = hid_messages(&c);
        assert_eq!(w.len(), 4);
        assert_eq!((w[1].1[0], w[2].1[12], w[3].1[12]), (99, 1, 0));
        c.release_all();
        assert_eq!(c.waiting().len(), 4);
        assert!(c.detach_gamepad(0) && !c.detach_gamepad(0));
    }

    #[test]
    fn release_all_reports_each_mouse_button() {
        let c = MirrorControl::new(false);
        c.mouse_button(true, at(1, 1), button::SECONDARY, button::SECONDARY);
        c.mouse_button(true, at(1, 1), button::PRIMARY, button::PRIMARY | button::SECONDARY);
        c.release_all();
        let ups: Vec<(u32, u32)> = c.waiting()[2..]
            .iter()
            .filter_map(|m| match m {
                ControlMessage::Touch { action: TouchAction::Up, action_button, buttons, .. } => {
                    Some((*action_button, *buttons))
                }
                _ => None,
            })
            .collect();
        assert_eq!(ups, [(button::PRIMARY, button::SECONDARY), (button::SECONDARY, 0)]);
    }

    #[test]
    fn a_finger_lifted_during_rotation_is_lifted_again() {
        let c = MirrorControl::new(false);
        let size = |width, height| VideoSize { width, height, client_resized: false };
        c.size_changed(size(1000, 2000));
        c.send(finger(TouchAction::Down, 1, 500));
        c.send(finger(TouchAction::Up, 1, 500));
        c.size_changed(size(2000, 1000));
        assert_eq!(c.video_size(), Some(size(2000, 1000)));
        let p = c.position(0.5, 1.0).unwrap();
        assert_eq!(p, Position { x: 1000, y: 999, width: 2000, height: 1000 });
        let last = c.waiting().pop().unwrap();
        let want = Position { x: 1000, y: 0, width: 2000, height: 1000 };
        assert!(matches!(last, ControlMessage::Touch { action: TouchAction::Up, position, .. } if position == want));
        // Lifted for the current size: nothing to repair.
        let n = c.waiting().len();
        c.size_changed(size(2000, 1000));
        assert_eq!(c.waiting().len(), n);
    }

    #[test]
    fn what_is_held_across_a_rotation_is_lifted_in_the_new_size() {
        let c = MirrorControl::new(false);
        let size = |width, height| VideoSize { width, height, client_resized: false };
        c.size_changed(size(1000, 2000));
        c.send(finger(TouchAction::Down, 1, 500));
        c.mouse_button(true, at(250, 1000), button::PRIMARY, button::PRIMARY);
        c.size_changed(size(2000, 1000));
        assert_eq!(c.waiting().len(), 2, "still held: nothing to lift yet");
        // A drag computed just before the rotation, queued just after it.
        c.mouse_move(at(500, 1000), button::PRIMARY);
        c.release_all();
        let mut lifted: Vec<(i32, i32, u16, u16)> = c.waiting()[3..]
            .iter()
            .filter_map(|m| match m {
                ControlMessage::Touch { action: TouchAction::Up, position: p, .. } => Some((p.x, p.y, p.width, p.height)),
                _ => None,
            })
            .collect();
        lifted.sort_unstable();
        assert_eq!(lifted, [(1000, 0, 2000, 1000), (1000, 500, 2000, 1000)]);
        let n = c.waiting().len();
        c.release_all();
        assert_eq!(c.waiting().len(), n, "nothing left to lift");
    }

    #[test]
    fn long_text_is_split_on_characters() {
        let c = MirrorControl::new(false);
        c.type_text(&"é".repeat(200));
        let parts: Vec<usize> = c
            .waiting()
            .iter()
            .map(|m| match m {
                ControlMessage::Text(t) => t.chars().count(),
                _ => 0,
            })
            .collect();
        assert_eq!(parts, [150, 50]);
    }

    #[tokio::test]
    async fn writer_sends_at_once_and_stops_on_close() {
        let c = MirrorControl::new(false);
        let (ours, mut theirs) = tokio::io::duplex(1 << 16);
        let task = tokio::spawn(write_messages(c.clone(), ours));
        c.send(ControlMessage::Rotate);
        let mut b = [0u8; 1];
        theirs.read_exact(&mut b).await.unwrap();
        assert_eq!(b, [11]);
        c.close();
        task.await.unwrap().unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn fast_motion_is_thinned_and_clicks_are_not_delayed() {
        let c = MirrorControl::new(false);
        let (ours, mut theirs) = tokio::io::duplex(1 << 16);
        let task = tokio::spawn(write_messages(c.clone(), ours));
        // A 1000 Hz mouse for 100 ms.
        for x in 0..100 {
            c.mouse_move(at(x, 0), 0);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let started = Instant::now();
        c.mouse_button(true, at(99, 0), button::PRIMARY, button::PRIMARY);
        let mut wire = Vec::new();
        let mut one = [0u8; 32];
        loop {
            theirs.read_exact(&mut one).await.unwrap();
            wire.push((one[1], i32::from_be_bytes([one[10], one[11], one[12], one[13]])));
            if one[1] == 0 {
                break;
            }
        }
        assert!(started.elapsed() < Duration::from_millis(1));
        assert!((20..=30).contains(&wire.len()), "{} messages", wire.len());
        assert_eq!(wire[0], (7, 0));
        assert_eq!(wire[wire.len() - 2..], [(7, 99), (0, 99)]);
        c.close();
        task.await.unwrap().unwrap();
    }

    /// Game mode's mouse: 1000 events per second arrive as 1000 reports, none held back.
    #[tokio::test(start_paused = true)]
    async fn a_captured_mouse_keeps_its_full_rate() {
        let c = MirrorControl::new(false);
        c.size_changed(SIZE);
        c.attach_mouse();
        let (ours, mut theirs) = tokio::io::duplex(1 << 16);
        let task = tokio::spawn(write_messages(c.clone(), ours));
        let mut create = vec![0u8; hid::mouse_create().encode().len()];
        theirs.read_exact(&mut create).await.unwrap();
        for _ in 0..100 {
            let sent = Instant::now();
            c.hid_mouse(1.0, 0.0, 0, 0.0, 0.0);
            let mut r = [0u8; 10];
            theirs.read_exact(&mut r).await.unwrap();
            assert_eq!(r, [13, 0, 2, 0, 5, 0, 1, 0, 0, 0]);
            assert_eq!(sent.elapsed(), Duration::ZERO, "no timer in between");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        c.close();
        assert!(c.is_over());
        task.await.unwrap().unwrap();
    }
}
