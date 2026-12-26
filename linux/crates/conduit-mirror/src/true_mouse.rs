//! The free pointer as a true mouse. scrcpy's server makes a finger of every left click and drag, and its
//! mouse events know no Ctrl or Shift. Conduit's own helper (`helper/`) runs beside it on the phone and
//! injects what a real mouse would send. See `helper/src/.../Main.java` for the other end.
//!
//! [`crate::MirrorControl`] sends each mouse event one way only: here while the helper runs, else through
//! scrcpy. A press and its release always go the same way.
//!
//! The helper is reached through the standard input of our own adb process and nothing else. Logs hold
//! times and states, never positions.

use std::collections::VecDeque;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use conduit_adb::{Adb, AdbError, Scid, Serial};
use conduit_scrcpy::output::VirtualDisplayInfo;
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{watch, Notify};

use crate::queue::MirrorControl;

#[cfg(mouse_helper)]
const JAR: Option<(&[u8], &str)> =
    Some((include_bytes!("../helper/conduit-mouse.jar"), include_str!("../helper/conduit-mouse.jar.sha256")));
#[cfg(not(mouse_helper))]
const JAR: Option<(&[u8], &str)> = None;

/// This build can do it.
pub fn is_built_in() -> bool {
    JAR.is_some()
}

const START: Duration = Duration::from_secs(10);
/// How long it may take to lift what is held and leave.
const LEAVE: Duration = Duration::from_secs(1);
/// Above this many waiting records motion and scrolling are dropped, and much above it the pipe is stuck.
const SOFT_LIMIT: usize = 256;
const HARD_LIMIT: usize = 4096;
/// Of a record's bytes, all big endian: type, button, u16 0, f32 x, f32 y, i32 meta, f32 h, f32 v.
const RECORD: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Kind {
    Press = 1,
    Release = 2,
    Move = 3,
    Scroll = 4,
    Leave = 5,
    Cancel = 6,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Record {
    kind: Kind,
    button: u8,
    /// Parts of the picture.
    at: (f32, f32),
    meta: u32,
    notches: (f32, f32),
}

impl Record {
    fn bytes(&self) -> [u8; RECORD] {
        let part = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let notches = |v: f32| if v.is_finite() { v.clamp(-64.0, 64.0) } else { 0.0 };
        let mut b = [0; RECORD];
        b[0] = self.kind as u8;
        b[1] = self.button;
        b[4..8].copy_from_slice(&part(self.at.0).to_be_bytes());
        b[8..12].copy_from_slice(&part(self.at.1).to_be_bytes());
        b[12..16].copy_from_slice(&self.meta.to_be_bytes());
        b[16..20].copy_from_slice(&notches(self.notches.0).to_be_bytes());
        b[20..24].copy_from_slice(&notches(self.notches.1).to_be_bytes());
        b
    }
}

#[derive(Default)]
struct State {
    on: bool,
    /// No more records come; the writer sends the rest and closes the helper's input.
    finishing: bool,
    waiting: VecDeque<Record>,
    meta: u32,
    /// Buttons whose press went this way.
    held: u8,
    /// The helper is gone with these held: the rest of that gesture goes nowhere.
    lost: u8,
}

/// The queue to the helper, a part of [`MirrorControl`].
#[derive(Default)]
pub(crate) struct TrueMouse {
    state: Mutex<State>,
    ready: Notify,
}

impl TrueMouse {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn is_on(&self) -> bool {
        self.state().on
    }

    pub fn set_meta(&self, meta: u32) {
        self.state().meta = meta;
    }

    /// `None`: this event is for scrcpy. `other`: a press that is still held went there.
    fn offer(&self, other: bool, f: impl FnOnce(&mut State) -> bool) -> Option<bool> {
        let mut st = self.state();
        if !st.on && st.lost == 0 || other {
            return None;
        }
        let r = f(&mut st);
        drop(st);
        self.ready.notify_one();
        Some(r)
    }

    pub fn button(&self, down: bool, at: (f32, f32), button: u32, other: bool) -> Option<bool> {
        let bit = u8::try_from(button & 0x1f).unwrap_or(0);
        self.offer(other, |st| {
            if st.lost != 0 {
                if !down {
                    st.lost &= !bit;
                }
                return false;
            }
            if bit.count_ones() != 1 || down == (st.held & bit != 0) {
                return false;
            }
            st.held ^= bit;
            st.push(if down { Kind::Press } else { Kind::Release }, bit, at, (0.0, 0.0))
        })
    }

    pub fn motion(&self, at: (f32, f32), other: bool) -> Option<bool> {
        self.offer(other, |st| st.lost == 0 && st.push(Kind::Move, 0, at, (0.0, 0.0)))
    }

    pub fn scroll(&self, at: (f32, f32), notches: (f32, f32), other: bool) -> Option<bool> {
        self.offer(other, |st| st.lost == 0 && st.push(Kind::Scroll, 0, at, notches))
    }

    /// The pointer left the picture.
    pub fn leave(&self) {
        let _ = self.offer(false, |st| st.on && st.push(Kind::Leave, 0, (0.0, 0.0), (0.0, 0.0)));
    }

    pub fn cancel(&self) {
        let _ = self.offer(false, |st| {
            st.held = 0;
            st.lost = 0;
            st.on && st.push(Kind::Cancel, 0, (0.0, 0.0), (0.0, 0.0))
        });
    }

    pub fn finish(&self) {
        self.state().finishing = true;
        self.ready.notify_one();
    }

    fn start(&self) {
        self.state().on = true;
    }

    fn stop(&self) {
        let mut st = self.state();
        st.on = false;
        st.lost = std::mem::take(&mut st.held);
        st.waiting.clear();
    }
}

impl State {
    fn push(&mut self, kind: Kind, button: u8, at: (f32, f32), notches: (f32, f32)) -> bool {
        let r = Record { kind, button, at, meta: self.meta, notches };
        match (kind, self.waiting.back_mut()) {
            // The newest position is enough.
            (Kind::Move, Some(w)) if w.kind == Kind::Move && w.meta == r.meta => {
                *w = r;
                return true;
            }
            (Kind::Scroll, Some(w)) if w.kind == Kind::Scroll && w.meta == r.meta => {
                w.at = at;
                w.notches.0 += notches.0;
                w.notches.1 += notches.1;
                return true;
            }
            _ => {}
        }
        let limit = if matches!(kind, Kind::Move | Kind::Scroll) { SOFT_LIMIT } else { HARD_LIMIT };
        if self.waiting.len() >= limit {
            return false;
        }
        self.waiting.push_back(r);
        true
    }
}

/// Sends what waits until the session is over.
async fn write_records(m: &TrueMouse, mut to: impl AsyncWrite + Unpin) -> std::io::Result<()> {
    loop {
        let ready = m.ready.notified();
        let (batch, over) = {
            let mut st = m.state();
            let all: Vec<u8> = st.waiting.drain(..).flat_map(|r| r.bytes()).collect();
            (all, st.finishing)
        };
        if !batch.is_empty() {
            to.write_all(&batch).await?;
            to.flush().await?;
        } else if over {
            return to.shutdown().await;
        } else {
            ready.await;
        }
    }
}

/// What the helper is for.
pub(crate) enum Target {
    /// The virtual display, once the phone has it.
    Virtual(watch::Receiver<Option<VirtualDisplayInfo>>),
    PhoneScreen,
}

/// Starts the helper and feeds it until the session ends. Whatever goes wrong only means that the mouse goes
/// through scrcpy (again).
pub(crate) async fn run(adb: Adb, serial: Serial, scid: Scid, target: Target, control: MirrorControl) {
    let Some((jar, sha256)) = JAR else { return };
    let begun = Instant::now();
    let display = match target {
        Target::PhoneScreen => 0,
        Target::Virtual(mut d) => match d.wait_for(Option::is_some).await.ok().and_then(|d| *d) {
            Some(d) if d.display_id != 0 => d.display_id,
            _ => return,
        },
    };
    let mouse = control.true_mouse_queue();
    let r = feed(&adb, &serial, scid, display, jar, sha256.trim(), mouse, begun).await;
    mouse.stop();
    match r {
        Ok(true) => {}
        // It did not leave by itself, or never started: its file may still be there.
        Ok(false) | Err(_) => {
            log::warn!("true mouse is off, the mouse goes through scrcpy");
            let _ = adb.clean_mouse_helper(&serial, scid).await;
        }
    }
}

/// True when the helper ran and left by itself.
#[allow(clippy::too_many_arguments)] // Called once.
async fn feed(
    adb: &Adb,
    serial: &Serial,
    scid: Scid,
    display: u32,
    jar: &[u8],
    sha256: &str,
    mouse: &TrueMouse,
    begun: Instant,
) -> Result<bool, AdbError> {
    let spawn = |e: std::io::Error| AdbError::Spawn(e.kind().to_string());
    let local = std::env::temp_dir().join(format!("conduit-mouse-{}-{}.jar", std::process::id(), scid.hex()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&local)
        .and_then(|mut f| f.write_all(jar));
    let pushed = match written {
        Ok(()) => adb.push_mouse_helper(serial, &local, sha256, scid).await,
        Err(e) => Err(spawn(e)),
    };
    let _ = std::fs::remove_file(&local);
    pushed?;

    let mut child = adb.spawn_mouse_helper(serial, scid, display, display == 0)?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else { return Ok(false) };
    let mut lines = BufReader::new(output).lines();
    let ready = async {
        while let Ok(Some(l)) = lines.next_line().await {
            if l.trim() == "ready" {
                return true;
            }
        }
        false
    };
    if !tokio::time::timeout(START, ready).await.unwrap_or(false) {
        return Ok(false);
    }
    log::info!("true mouse ready after {} ms", begun.elapsed().as_millis());
    mouse.start();
    let done = tokio::select! {
        r = write_records(mouse, input) => r.is_ok(),
        _ = child.wait() => false,
    };
    if !done {
        return Ok(false);
    }
    let left = tokio::time::timeout(LEAVE, child.wait()).await;
    Ok(matches!(left, Ok(Ok(s)) if s.success()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(m: &TrueMouse) -> Vec<(Kind, u8, u32)> {
        m.state().waiting.iter().map(|r| (r.kind, r.button, r.meta)).collect()
    }

    #[test]
    fn records_are_what_the_helper_accepts() {
        let r = Record { kind: Kind::Press, button: 2, at: (0.5, 2.0), meta: 0x3001, notches: (f32::NAN, -99.0) };
        let mut want = vec![1, 2, 0, 0, 0x3f, 0, 0, 0, 0x3f, 0x80, 0, 0, 0, 0, 0x30, 1, 0, 0, 0, 0];
        want.extend((-64.0f32).to_be_bytes());
        assert_eq!(r.bytes()[..], want);
    }

    #[test]
    fn one_way_for_a_whole_gesture() {
        let m = TrueMouse::default();
        let at = (0.5, 0.5);
        assert_eq!(m.button(true, at, 1, false), None, "off: scrcpy's");
        m.start();
        assert_eq!(m.motion(at, true), None, "a drag that began at scrcpy ends there");
        assert_eq!(m.button(false, at, 1, true), None);
        m.set_meta(0x3000);
        assert_eq!(m.button(true, at, 1, false), Some(true));
        assert_eq!(m.motion((0.6, 0.5), false), Some(true));
        assert_eq!(m.motion((0.7, 0.5), false), Some(true));
        assert_eq!(kinds(&m), [(Kind::Press, 1, 0x3000), (Kind::Move, 0, 0x3000)]);
        // The helper dies in the middle of a drag: nothing of it reaches scrcpy, the next click does.
        m.stop();
        assert_eq!(m.motion(at, false), Some(false));
        assert_eq!(m.button(false, at, 1, false), Some(false));
        assert_eq!(m.button(true, at, 1, false), None);
    }

    #[test]
    fn nothing_piles_up_and_nothing_is_said_twice() {
        let m = TrueMouse::default();
        m.start();
        let at = (0.1, 0.1);
        assert_eq!(m.button(false, at, 1, false), Some(false), "never pressed");
        m.button(true, at, 1, false);
        assert_eq!(m.button(true, at, 1, false), Some(false));
        m.scroll(at, (0.0, 0.25), false);
        m.scroll(at, (0.0, 0.5), false);
        m.cancel();
        m.leave();
        let k: Vec<Kind> = kinds(&m).iter().map(|k| k.0).collect();
        assert_eq!(k, [Kind::Press, Kind::Scroll, Kind::Cancel, Kind::Leave]);
        assert_eq!(m.state().waiting[1].notches, (0.0, 0.75));
        for n in 0..10_000u32 {
            m.set_meta(n % 2);
            m.motion(at, false);
        }
        assert!(m.state().waiting.len() <= SOFT_LIMIT);
    }
}
