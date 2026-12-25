//! Controllers connected to this computer, passed on to the phone as Xbox 360 controllers.
//!
//! Only controllers are ever opened: what a device is gets decided from its description in `/sys`, and
//! everything with letters or a mouse button stays closed. The desktop hands controllers to the user who
//! sits in front of it (udev's `uaccess`), so no special rights are needed. Devices are open only while
//! the phone's picture has the keyboard; the phone keeps its controller meanwhile, at rest.
//!
//! Rumble is not passed on: the virtual controller has no motors.

use conduit_mirror::{gamepad as pad, GamepadState, MirrorControl, MAX_GAMEPADS};
use evdev::Device;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinSet;

/// How often to look for a controller that was plugged in.
const LOOK: Duration = Duration::from_secs(1);

// linux/input-event-codes.h
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const KEY_A: u16 = 30;
const BTN_LEFT: u16 = 0x110;
const BTN_SOUTH: u16 = 0x130;
const BTN_EAST: u16 = 0x131;
const BTN_NORTH: u16 = 0x133;
const BTN_WEST: u16 = 0x134;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_TL2: u16 = 0x138;
const BTN_TR2: u16 = 0x139;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_MODE: u16 = 0x13c;
const BTN_THUMBL: u16 = 0x13d;
const BTN_THUMBR: u16 = 0x13e;
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_DOWN: u16 = 0x221;
const BTN_DPAD_LEFT: u16 = 0x222;
const BTN_DPAD_RIGHT: u16 = 0x223;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_Z: u16 = 2;
const ABS_RX: u16 = 3;
const ABS_RY: u16 = 4;
const ABS_RZ: u16 = 5;
const ABS_GAS: u16 = 9;
const ABS_BRAKE: u16 = 10;
const ABS_HAT0X: u16 = 16;
const ABS_HAT0Y: u16 = 17;

/// A bit of a `/sys/class/input/*/device/capabilities/*` file: words of 64 bits in hexadecimal, the
/// highest first.
fn has_bit(words: &str, bit: u16) -> bool {
    let word = words.split_ascii_whitespace().rev().nth(usize::from(bit / 64));
    word.and_then(|w| u64::from_str_radix(w, 16).ok()).is_some_and(|w| w >> (bit % 64) & 1 == 1)
}

/// A controller, by what it can report. Its motion sensors and touchpad are devices of their own and are
/// not one, and neither is anything one could type or point with.
fn is_controller(keys: &str, axes: &str) -> bool {
    has_bit(keys, BTN_SOUTH)
        && has_bit(axes, ABS_X)
        && has_bit(axes, ABS_Y)
        && !has_bit(keys, KEY_A)
        && !has_bit(keys, BTN_LEFT)
}

/// Device nodes of the controllers that are connected, without opening any device.
fn controllers(sys: &Path, dev: &Path) -> Vec<PathBuf> {
    let Ok(list) = std::fs::read_dir(sys) else { return Vec::new() };
    let mut found: Vec<PathBuf> = list
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("event"))
        .filter(|e| {
            let read = |what| std::fs::read_to_string(e.path().join("device/capabilities").join(what)).unwrap_or_default();
            is_controller(&read("key"), &read("abs"))
        })
        .map(|e| dev.join(e.file_name()))
        .collect();
    found.sort();
    found
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    LeftX,
    LeftY,
    RightX,
    RightY,
    LeftTrigger,
    RightTrigger,
    DpadX,
    DpadY,
}

/// Turns one device's events into [`GamepadState`].
struct Mapping {
    /// (code, meaning, lowest, highest)
    axes: Vec<(u16, Axis, i32, i32)>,
    /// `BTN_NORTH` and `BTN_WEST` are where the button is. Drivers of the Xbox kind use the same numbers
    /// for "X" and "Y", which are west and north.
    by_place: bool,
    /// No analog triggers: the buttons stand in.
    digital_triggers: bool,
    state: GamepadState,
}

impl Mapping {
    /// `axes`: (code, lowest, highest) of everything the device reports.
    fn new(vendor: u16, axes: &[(u16, i32, i32)]) -> Mapping {
        let has = |code| axes.iter().any(|a| a.0 == code);
        // Two layouts exist: the right stick on RX and RY with triggers on Z and RZ, or the right stick on
        // Z and RZ with triggers, if any, on the pedals' axes.
        let common = has(ABS_RX) && has(ABS_RY);
        let meaning = |code| {
            Some(match code {
                ABS_X => Axis::LeftX,
                ABS_Y => Axis::LeftY,
                ABS_RX if common => Axis::RightX,
                ABS_RY if common => Axis::RightY,
                ABS_Z if common => Axis::LeftTrigger,
                ABS_RZ if common => Axis::RightTrigger,
                ABS_Z => Axis::RightX,
                ABS_RZ => Axis::RightY,
                ABS_BRAKE => Axis::LeftTrigger,
                ABS_GAS => Axis::RightTrigger,
                ABS_HAT0X => Axis::DpadX,
                ABS_HAT0Y => Axis::DpadY,
                _ => return None,
            })
        };
        let axes: Vec<_> = axes
            .iter()
            .filter(|(_, low, high)| high > low)
            .filter_map(|(code, low, high)| Some((*code, meaning(*code)?, *low, *high)))
            .collect();
        Mapping {
            digital_triggers: !axes.iter().any(|a| matches!(a.1, Axis::LeftTrigger | Axis::RightTrigger)),
            axes,
            // Sony and Nintendo drivers follow the kernel's own rules.
            by_place: matches!(vendor, 0x054c | 0x057e),
            state: GamepadState::default(),
        }
    }

    fn button(&mut self, code: u16, down: bool) {
        let bit = match code {
            BTN_SOUTH => pad::SOUTH,
            BTN_EAST => pad::EAST,
            BTN_NORTH if self.by_place => pad::NORTH,
            BTN_WEST if self.by_place => pad::WEST,
            BTN_NORTH => pad::WEST,
            BTN_WEST => pad::NORTH,
            BTN_TL => pad::LEFT_SHOULDER,
            BTN_TR => pad::RIGHT_SHOULDER,
            BTN_SELECT => pad::SELECT,
            BTN_START => pad::START,
            BTN_MODE => pad::GUIDE,
            BTN_THUMBL => pad::LEFT_STICK,
            BTN_THUMBR => pad::RIGHT_STICK,
            BTN_TL2 | BTN_TR2 if self.digital_triggers => {
                let t = if code == BTN_TL2 { &mut self.state.left_trigger } else { &mut self.state.right_trigger };
                *t = if down { 0x7fff } else { 0 };
                return;
            }
            BTN_DPAD_UP | BTN_DPAD_DOWN | BTN_DPAD_LEFT | BTN_DPAD_RIGHT => {
                let (x, y) = &mut self.state.dpad;
                let (side, to) = match code {
                    BTN_DPAD_UP => (y, -1),
                    BTN_DPAD_DOWN => (y, 1),
                    BTN_DPAD_LEFT => (x, -1),
                    _ => (x, 1),
                };
                if down {
                    *side = to;
                } else if *side == to {
                    *side = 0;
                }
                return;
            }
            _ => return,
        };
        if down {
            self.state.buttons |= bit;
        } else {
            self.state.buttons &= !bit;
        }
    }

    fn axis(&mut self, code: u16, value: i32) {
        let Some((_, axis, low, high)) = self.axes.iter().find(|a| a.0 == code) else { return };
        // 0.0 to 1.0; in range for the casts below.
        let part = (f64::from(value) - f64::from(*low)) / (f64::from(*high) - f64::from(*low));
        let part = part.clamp(0.0, 1.0);
        let stick = (part * 65_535.0 - 32_768.0).round() as i16;
        let trigger = (part * 32_767.0).round() as u16;
        let s = &mut self.state;
        match axis {
            Axis::LeftX => s.left.0 = stick,
            Axis::LeftY => s.left.1 = stick,
            Axis::RightX => s.right.0 = stick,
            Axis::RightY => s.right.1 = stick,
            Axis::LeftTrigger => s.left_trigger = trigger,
            Axis::RightTrigger => s.right_trigger = trigger,
            Axis::DpadX => s.dpad.0 = value.signum() as i8,
            Axis::DpadY => s.dpad.1 = value.signum() as i8,
        }
    }

    /// One event; true at the end of a group, when the state is complete.
    fn event(&mut self, kind: u16, code: u16, value: i32) -> bool {
        match kind {
            // 2 repeats a held key.
            EV_KEY => self.button(code, value != 0),
            EV_ABS => self.axis(code, value),
            _ => {}
        }
        kind == EV_SYN
    }
}

/// The controllers of one connection to the phone. Dropping it takes them off the phone.
pub struct Gamepads {
    active: watch::Sender<bool>,
    task: tokio::task::AbortHandle,
    count: Arc<AtomicUsize>,
    control: MirrorControl,
}

impl Gamepads {
    pub fn start(runtime: &tokio::runtime::Handle, control: MirrorControl) -> Gamepads {
        let (active, on) = watch::channel(false);
        let count = Arc::new(AtomicUsize::new(0));
        let task = runtime.spawn(run(control.clone(), on, Arc::clone(&count))).abort_handle();
        Gamepads { active, task, count, control }
    }

    /// Whether what is pressed goes to the phone. Off: every device here is closed.
    pub fn set_active(&self, on: bool) {
        self.active.send_if_modified(|a| std::mem::replace(a, on) != on);
    }

    /// Controllers the phone has now.
    pub fn count(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }
}

impl Drop for Gamepads {
    fn drop(&mut self) {
        self.task.abort();
        for slot in 0..MAX_GAMEPADS {
            self.control.detach_gamepad(slot);
        }
    }
}

/// What is connected, and the ones of it that were not open yet.
fn look(open: &HashSet<PathBuf>) -> (Vec<PathBuf>, Vec<(PathBuf, Device)>) {
    let here = controllers(Path::new("/sys/class/input"), Path::new("/dev/input"));
    // Just plugged in, a device may not be ours yet: the next look tries again.
    let new = here.iter().filter(|p| !open.contains(*p)).filter_map(|p| Some((p.clone(), Device::open(p).ok()?)));
    let new = new.collect();
    (here, new)
}

async fn run(control: MirrorControl, mut active: watch::Receiver<bool>, count: Arc<AtomicUsize>) {
    // The phone's controllers: the device here each one stands for.
    let mut slots: [Option<PathBuf>; MAX_GAMEPADS as usize] = Default::default();
    let mut readers: JoinSet<PathBuf> = JoinSet::new();
    let mut open: HashSet<PathBuf> = HashSet::new();
    while !control.is_over() {
        if !*active.borrow_and_update() {
            readers.shutdown().await;
            open.clear();
            for slot in 0..MAX_GAMEPADS {
                control.gamepad(slot, GamepadState::default());
            }
            if active.changed().await.is_err() {
                return;
            }
            continue;
        }
        let known = open.clone();
        let Ok((here, new)) = tokio::task::spawn_blocking(move || look(&known)).await else { return };
        for (slot, s) in (0..).zip(&mut slots) {
            if s.as_ref().is_some_and(|p| !here.contains(p)) {
                *s = None;
                control.detach_gamepad(slot);
            }
        }
        for (path, device) in new {
            let same = slots.iter().position(|s| s.as_ref() == Some(&path));
            let Some(i) = same.or_else(|| slots.iter().position(Option::is_none)) else { break };
            let Ok(slot) = u8::try_from(i) else { break };
            if !control.attach_gamepad(slot) {
                break;
            }
            slots[i] = Some(path.clone());
            open.insert(path.clone());
            let control = control.clone();
            readers.spawn(async move {
                read(device, slot, &control).await;
                path
            });
        }
        count.store(slots.iter().flatten().count(), Ordering::Relaxed);
        tokio::select! {
            r = active.changed() => if r.is_err() { return },
            // Unplugged: the next look takes it off the phone, or opens it again after a hiccup.
            Some(gone) = readers.join_next() => match gone {
                Ok(path) => {
                    open.remove(&path);
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(_) => return,
            },
            () = tokio::time::sleep(LOOK) => {}
        }
    }
}

/// Passes one device on until it is gone.
async fn read(device: Device, slot: u8, control: &MirrorControl) {
    let axes: Vec<_> = device
        .get_absinfo()
        .map(|all| all.map(|(code, i)| (code.0, i.minimum(), i.maximum())).collect())
        .unwrap_or_default();
    let mut map = Mapping::new(device.input_id().vendor(), &axes);
    // What is held already.
    if let Ok(all) = device.get_absinfo() {
        for (code, i) in all {
            map.axis(code.0, i.value());
        }
    }
    if let Ok(keys) = device.get_key_state() {
        for k in keys.iter() {
            map.button(k.0, true);
        }
    }
    control.gamepad(slot, map.state);
    let Ok(mut events) = device.into_event_stream() else { return };
    while let Ok(e) = events.next_event().await {
        if map.event(e.event_type().0, e.code(), e.value()) {
            control.gamepad(slot, map.state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This computer's real keyboard, mouse and touchpad, as the kernel describes them.
    const KEYBOARD: &str = "20000 6000000000000020 0 0 10500f02100007 ff803078f900d401 feffffdfffefffff fffffffffffffffe";
    const MOUSE: &str = "30000 0 0 0 0";
    const TOUCHPAD: &str = "e520 10000 0 0 0 0";
    const XBOX: &str = "7cdb000000000000 0 0 0 0";
    const XBOX_AXES: &str = "3003f";

    #[test]
    fn only_controllers_are_opened() {
        assert!(is_controller(XBOX, XBOX_AXES));
        assert!(!is_controller(KEYBOARD, "0") && !is_controller(MOUSE, "0") && !is_controller(TOUCHPAD, "2e0800000000003"));
        // Its motion sensors: axes without buttons.
        assert!(!is_controller("0", "3f"));
        // A keyboard that says it is a controller as well.
        assert!(!is_controller("7cdb000000000000 0 0 0 40000000", XBOX_AXES));
        assert!(!is_controller("", "") && !is_controller("nonsense", "?"));
    }

    #[test]
    fn finds_controllers_in_sys_without_touching_dev() {
        let root = std::env::temp_dir().join(format!("conduit-gamepads-{}", std::process::id()));
        let device = |name: &str, keys: &str, axes: &str| {
            let dir = root.join(name).join("device/capabilities");
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(dir.join("key"), format!("{keys}\n")).expect("key");
            std::fs::write(dir.join("abs"), format!("{axes}\n")).expect("abs");
        };
        device("event3", KEYBOARD, "0");
        device("event7", MOUSE, "0");
        device("event21", XBOX, XBOX_AXES);
        device("js0", XBOX, XBOX_AXES);
        let found = controllers(&root, Path::new("/nowhere"));
        std::fs::remove_dir_all(&root).expect("clean");
        assert_eq!(found, [PathBuf::from("/nowhere/event21")]);
        assert!(controllers(&root, Path::new("/nowhere")).is_empty(), "no such folder");
    }

    const XBOX_RANGES: [(u16, i32, i32); 8] = [
        (ABS_X, -32768, 32767),
        (ABS_Y, -32768, 32767),
        (ABS_Z, 0, 255),
        (ABS_RX, -32768, 32767),
        (ABS_RY, -32768, 32767),
        (ABS_RZ, 0, 255),
        (ABS_HAT0X, -1, 1),
        (ABS_HAT0Y, -1, 1),
    ];

    #[test]
    fn an_xbox_controller() {
        let mut m = Mapping::new(0x045e, &XBOX_RANGES);
        for (code, v) in [(ABS_X, -32768), (ABS_Y, 32767), (ABS_RX, 0), (ABS_Z, 255), (ABS_RZ, 0), (ABS_HAT0Y, -1)] {
            assert!(!m.event(EV_ABS, code, v));
        }
        for code in [BTN_SOUTH, BTN_NORTH, BTN_START, BTN_TL2] {
            m.event(EV_KEY, code, 1);
        }
        assert!(m.event(EV_SYN, 0, 0));
        let s = m.state;
        assert_eq!((s.left, s.right, s.left_trigger, s.right_trigger), ((-32768, 32767), (0, 0), 32767, 0));
        // This driver's 0x133 is the button with the X on it, on the left.
        assert_eq!((s.buttons, s.dpad), (pad::SOUTH | pad::WEST | pad::START, (0, -1)));
        m.event(EV_KEY, BTN_SOUTH, 0);
        assert_eq!(m.state.buttons, pad::WEST | pad::START);
    }

    #[test]
    fn other_layouts() {
        // PlayStation: sticks from 0 to 255, places instead of letters.
        let sony: Vec<_> = XBOX_RANGES.map(|(c, l, h)| if c < ABS_HAT0X { (c, 0, 255) } else { (c, l, h) }).into();
        let mut m = Mapping::new(0x054c, &sony);
        m.event(EV_KEY, BTN_NORTH, 1);
        m.event(EV_ABS, ABS_X, 128);
        assert_eq!(m.state.buttons, pad::NORTH);
        assert!(m.state.left.0.abs() < 200, "the middle stays the middle");
        // Right stick on Z and RZ, no analog triggers, direction pad as buttons.
        let mut m = Mapping::new(0x0079, &[(ABS_X, 0, 255), (ABS_Y, 0, 255), (ABS_Z, 0, 255), (ABS_RZ, 0, 255)]);
        m.event(EV_ABS, ABS_RZ, 255);
        m.event(EV_KEY, BTN_TR2, 1);
        for (code, v) in [(BTN_DPAD_LEFT, 1), (BTN_DPAD_RIGHT, 1), (BTN_DPAD_LEFT, 0)] {
            m.event(EV_KEY, code, v);
        }
        assert_eq!((m.state.right.1, m.state.right_trigger, m.state.dpad), (32767, 32767, (1, 0)));
        // A broken range is left out instead of dividing by zero.
        let mut m = Mapping::new(0, &[(ABS_X, 5, 5)]);
        m.event(EV_ABS, ABS_X, 5);
        assert_eq!(m.state, GamepadState::default());
    }
}
