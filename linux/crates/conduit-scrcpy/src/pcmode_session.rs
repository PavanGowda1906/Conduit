//! One PC Mode session, from start to the phone's settings being back.
//!
//! The whole lifecycle is one task ([`run`]), so there is one order of things and no races
//! between a start that is still running and a stop:
//!
//! ```text
//! prepare settings -> start display -> wait for its id -> running
//!       |                  |                |               |   stop, exit, unplug, switch
//!       +------------------+----------------+---------------+-> leaving -> display stopped
//!                                                               -> settings restored -> ended
//! ```
//!
//! Every way out goes through the restore, also when preparing failed half-way.
//!
//! What shows the desktop is behind [`DesktopDisplay`]: an external scrcpy window, or an engine
//! that draws inside Conduit's own window. What the app does around it (phone settings, window
//! list, taskbar) is behind [`SessionHost`]. Neither trait needs `Send`: both live on the UI
//! thread. The task runs on any executor.
//!
//! ```ignore
//! let (handle, inbox) = pcmode_session::channel();
//! spawn_local(async move { let end = pcmode_session::run(&host, &*display, start, inbox).await; });
//! handle.resize(1600, 900, 160);
//! handle.stop(None);               // idempotent, at any time
//! ```
//!
//! App quit is the one end this task does not see: the main loop is gone. The host then calls
//! [`crate::guard::FreeformSettingsGuard::restore`] itself, and what even that cannot do is in
//! the journal for the next start.

use std::future::{poll_fn, Future};
use std::pin::{pin, Pin};
use std::task::Poll;
use std::time::Duration;

use conduit_adb::Serial;
use tokio::sync::mpsc;

use crate::config::DesktopOptions;
use crate::output::VirtualDisplayInfo;
use crate::pcmode::{DesktopDisplayPlan, PcModeEvent, SettingsRestoreOutcome};

/// The display must report its id within this (R-36).
pub const LAUNCH_DEADLINE: Duration = Duration::from_secs(20);
/// Longest wait for the desktop to close before the display is taken away anyway.
pub const CLOSE_DESKTOP_LIMIT: Duration = Duration::from_millis(2500);

/// A future of the UI thread.
pub type LocalFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// What a display is started with.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayStart {
    /// The paired phone; the only one the engine may address.
    pub serial: Serial,
    /// Size and density, and the window of an external engine.
    pub plan: DesktopDisplayPlan,
    /// The same size with codec, bit rate, sound and input.
    pub options: DesktopOptions,
}

/// What an engine reports while its display exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayEvent {
    /// The phone created the display. Again after a lost connection came back: the engine then made
    /// a new display (usually with another id), and the desktop starts over on it.
    Ready(VirtualDisplayInfo),
    /// The display took another size after [`DesktopDisplay::resize`] (same id).
    Resized(VirtualDisplayInfo),
    /// The display is gone and nobody called [`DesktopDisplay::stop`]: the window was closed, the
    /// engine crashed, the phone was unplugged. `message` explains it to the user; `None` for a
    /// normal end.
    Exited { message: Option<String> },
}

/// Creates, resizes and ends the virtual display. One value serves one session at a time.
pub trait DesktopDisplay {
    /// Starts the display and resolves once the engine is up; [`DisplayEvent::Ready`] may come
    /// before or after that. `Err` is a message for the user, with nothing left running.
    ///
    /// The future may be dropped before it resolves; [`stop`](Self::stop) is called then.
    fn start(
        &self,
        start: DisplayStart,
        events: DisplayEvents,
    ) -> LocalFuture<'_, Result<(), String>>;

    /// Asks for another size (device pixels) and density; the answer is
    /// [`DisplayEvent::Resized`]. `false` when this engine cannot, which is the default.
    fn resize(&self, _width: u32, _height: u32, _dpi: u32) -> bool {
        false
    }

    /// Ends the display and resolves once the phone no longer has it. Called once for every
    /// start that did not fail or exit on its own, also while that start is still under way.
    fn stop(&self) -> LocalFuture<'_, ()>;

    /// The desktop is drawn in Conduit's own window, which brings its own taskbar and backdrop.
    fn is_embedded(&self) -> bool {
        false
    }
}

/// What the app does around the display. Methods without a future must not block.
pub trait SessionHost {
    /// The next step of the lifecycle ([`crate::pcmode::PcModePhase::handling`]).
    fn phase(&self, event: PcModeEvent);
    /// Something the user should read.
    fn message(&self, text: String);
    /// Journals and sets the phone's window settings ([`crate::guard`]).
    fn prepare(&self) -> LocalFuture<'_, Result<(), String>>;
    /// The display is there: start the desktop and the window list. Called again for a display that
    /// took the place of the first one.
    fn running(&self, display: VirtualDisplayInfo);
    /// The display has another size.
    fn resized(&self, display: VirtualDisplayInfo);
    /// The session ends. Stop reading windows; resolve once no window action is on its way.
    fn leaving(&self) -> LocalFuture<'_, ()>;
    /// Closes Conduit's desktop, so its display can go without the desktop landing on the
    /// phone's own screen.
    fn close_desktop(&self, display_id: u32) -> LocalFuture<'_, ()>;
    /// Puts the phone's settings back. Called exactly once in every session.
    fn restore(&self) -> LocalFuture<'_, SettingsRestoreOutcome>;
    /// Closes a desktop that reached the phone's own screen all the same.
    fn sweep_phone(&self) -> LocalFuture<'_, ()>;
    fn sleep(&self, time: Duration) -> LocalFuture<'_, ()>;
}

enum Input {
    Display(DisplayEvent),
    Resize(u32, u32, u32),
    Stop(Option<String>),
}

/// The app's end of a session. Clones control the same session; after its end they do nothing.
#[derive(Clone, Debug)]
pub struct SessionHandle(mpsc::UnboundedSender<Input>);

/// The engine's end of a session. Events of a session that has ended go nowhere, so a late one
/// can never be taken for the next session's.
#[derive(Clone, Debug)]
pub struct DisplayEvents(mpsc::UnboundedSender<Input>);

/// The inbox [`run`] reads.
#[derive(Debug)]
pub struct SessionInbox {
    rx: mpsc::UnboundedReceiver<Input>,
    tx: mpsc::UnboundedSender<Input>,
}

pub fn channel() -> (SessionHandle, SessionInbox) {
    let (tx, rx) = mpsc::unbounded_channel();
    (SessionHandle(tx.clone()), SessionInbox { rx, tx })
}

impl SessionHandle {
    /// Ends the session; `reason` is shown to the user. Safe at any time and more than once.
    pub fn stop(&self, reason: Option<String>) {
        let _ = self.0.send(Input::Stop(reason));
    }

    /// Another size for the running display, for engines that can. Only the last of several
    /// waiting requests is used.
    pub fn resize(&self, width: u32, height: u32, dpi: u32) {
        let _ = self.0.send(Input::Resize(width, height, dpi));
    }

    pub fn is_over(&self) -> bool {
        self.0.is_closed()
    }
}

impl DisplayEvents {
    pub fn send(&self, event: DisplayEvent) {
        let _ = self.0.send(Input::Display(event));
    }
}

/// Runs one session to its end and returns what the restore achieved. The caller has checked that
/// no other session runs on this phone.
pub async fn run(
    host: &dyn SessionHost,
    display: &dyn DesktopDisplay,
    start: DisplayStart,
    mut inbox: SessionInbox,
) -> SettingsRestoreOutcome {
    host.phase(PcModeEvent::Start);
    let shown = session(host, display, start, &mut inbox).await;
    // Nothing that arrives from here on belongs to a running session.
    inbox.rx.close();
    let outcome = host.restore().await;
    if shown {
        host.sweep_phone().await;
    }
    host.phase(PcModeEvent::Ended);
    outcome
}

/// Up to the display being gone. `true` when it had come up.
async fn session(
    host: &dyn SessionHost,
    display: &dyn DesktopDisplay,
    start: DisplayStart,
    inbox: &mut SessionInbox,
) -> bool {
    // Preparing is never cut short: the restore has to see everything it did.
    let mut stopped = false;
    let prepared = {
        let mut prepare = host.prepare();
        loop {
            match either(&mut prepare, inbox.rx.recv(), true).await {
                Either::Done(r) => break r,
                Either::Input(Some(Input::Stop(reason))) if !stopped => {
                    stopped = true;
                    leave(host, reason);
                }
                Either::Input(_) => {}
            }
        }
    };
    if stopped {
        return false;
    }
    if let Err(why) = prepared {
        leave(host, Some(why));
        return false;
    }
    host.phase(PcModeEvent::Prepared);

    let events = DisplayEvents(inbox.tx.clone());
    let mut early = Vec::new();
    let started = {
        let mut starting = display.start(start, events);
        loop {
            match either(&mut starting, inbox.rx.recv(), true).await {
                Either::Done(r) => break Some(r),
                Either::Input(Some(Input::Stop(reason))) => {
                    leave(host, reason);
                    break None;
                }
                Either::Input(Some(other)) => early.push(other),
                Either::Input(None) => {}
            }
        }
    };
    match started {
        Some(Ok(())) => {}
        Some(Err(why)) => {
            leave(host, Some(why));
            return false;
        }
        None => {
            host.leaving().await;
            display.stop().await;
            return false;
        }
    }

    let mut shown: Option<VirtualDisplayInfo> = None;
    // Asked for while there was no display to resize.
    let mut wanted: Option<(u32, u32, u32)> = None;
    let mut deadline = host.sleep(LAUNCH_DEADLINE);
    let mut early = early.into_iter();
    let gone = loop {
        let input = match early.next() {
            Some(i) => i,
            None => match either(&mut deadline, inbox.rx.recv(), shown.is_none()).await {
                Either::Done(()) => {
                    leave(host, Some(NO_DISPLAY.into()));
                    break false;
                }
                Either::Input(Some(i)) => i,
                // Cannot happen while `inbox.tx` lives.
                Either::Input(None) => break false,
            },
        };
        match newest(input, &mut inbox.rx) {
            (Input::Stop(reason), _) => {
                leave(host, reason);
                break false;
            }
            (Input::Display(DisplayEvent::Exited { message }), _) => {
                leave(host, message);
                break true;
            }
            (Input::Display(DisplayEvent::Ready(info)), _) => {
                shown = Some(info);
                host.phase(PcModeEvent::DisplayReady(info));
                host.running(info);
                if let Some((w, h, dpi)) = wanted.filter(|w| *w != (info.width, info.height, info.dpi)) {
                    display.resize(w, h, dpi);
                }
            }
            (Input::Display(DisplayEvent::Resized(info)), _) => {
                if shown.is_some_and(|d| d.display_id == info.display_id && d != info) {
                    shown = Some(info);
                    host.phase(PcModeEvent::Resized(info));
                    host.resized(info);
                }
            }
            (Input::Resize(w, h, dpi), next) => {
                wanted = Some((w, h, dpi));
                let now = shown.map(|d| (d.width, d.height, d.dpi));
                if now.is_some_and(|now| now != (w, h, dpi)) {
                    display.resize(w, h, dpi);
                }
                // What came after the resizes that were skipped.
                early = next
                    .into_iter()
                    .chain(early)
                    .collect::<Vec<_>>()
                    .into_iter();
            }
        }
    };
    host.leaving().await;
    if gone {
        return shown.is_some();
    }
    if let Some(info) = shown {
        // A phone that hangs must not keep the window on screen.
        let mut limit = host.sleep(CLOSE_DESKTOP_LIMIT);
        let _ = either(&mut limit, host.close_desktop(info.display_id), true).await;
    }
    display.stop().await;
    shown.is_some()
}

const NO_DISPLAY: &str = "The phone did not create the PC Mode display. PC Mode was stopped; try \
     again, or update scrcpy (version 3.0 or later is needed).";

fn leave(host: &dyn SessionHost, message: Option<String>) {
    if let Some(m) = message {
        host.message(m);
    }
    host.phase(PcModeEvent::Stop);
}

/// Skips to the last of several resizes in a row; the input that ended the row comes along.
fn newest(input: Input, rx: &mut mpsc::UnboundedReceiver<Input>) -> (Input, Option<Input>) {
    let mut input = input;
    if !matches!(input, Input::Resize(..)) {
        return (input, None);
    }
    while let Ok(next) = rx.try_recv() {
        if !matches!(next, Input::Resize(..)) {
            return (input, Some(next));
        }
        input = next;
    }
    (input, None)
}

enum Either<A, B> {
    Done(A),
    Input(B),
}

/// Whichever is ready first, `a` before `b`. `a` is left alone unless `poll_a`.
async fn either<A, B>(
    a: &mut LocalFuture<'_, A>,
    b: impl Future<Output = B>,
    poll_a: bool,
) -> Either<A, B> {
    let mut b = pin!(b);
    poll_fn(|cx| {
        if poll_a {
            if let Poll::Ready(v) = a.as_mut().poll(cx) {
                return Poll::Ready(Either::Done(v));
            }
        }
        b.as_mut().poll(cx).map(Either::Input)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::{load_journals, FreeformSettingsGuard};
    use crate::pcmode::PcModePhase;
    use conduit_adb::{Adb, AdbPath};
    use std::cell::{Cell, RefCell};
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::Arc;

    const FREEFORM: &str = "enable_freeform_support";
    const FORCED: &str = "force_desktop_mode_on_external_displays";

    const INFO: VirtualDisplayInfo = VirtualDisplayInfo {
        width: 1920,
        height: 968,
        dpi: 150,
        display_id: 42,
    };

    /// An adb that keeps one phone's settings in files. Never the real one.
    struct FakePhone {
        dir: PathBuf,
        adb: Adb,
        serial: Serial,
    }

    impl FakePhone {
        fn new(name: &str) -> FakePhone {
            use std::os::unix::fs::PermissionsExt;
            let dir =
                std::env::temp_dir().join(format!("conduit-pcmode-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let script = dir.join("adb");
            let d = dir.display();
            std::fs::write(
                &script,
                format!(
                    r#"#!/bin/sh
[ "$1" = probe ] && exit 0
[ "$1 $2 $3" = "-s PHONE1 shell" ] || exit 9
[ -e {d}/unplugged ] && {{ echo "error: device 'PHONE1' not found" >&2; exit 1; }}
[ -e {d}/slow ] && sleep 0.2
set -- $4
case "$1 $2" in
"getprop ro.serialno") echo HW1 ;;
"settings get") cat "{d}/$4" 2>/dev/null || echo null ;;
"settings put") echo "$5" > "{d}/$4" ;;
"settings delete") rm -f "{d}/$4" ;;
*) exit 0 ;;
esac
"#
                ),
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            // Another test may fork while the script is still open for writing (ETXTBSY).
            for _ in 0..200 {
                match std::process::Command::new(&script).arg("probe").status() {
                    Err(e) if e.raw_os_error() == Some(26) => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    _ => break,
                }
            }
            let phone = FakePhone {
                adb: Adb::new(AdbPath::from_path(&script).unwrap()),
                serial: Serial::parse("PHONE1").unwrap(),
                dir,
            };
            phone.set(FREEFORM, "0");
            phone
        }

        fn set(&self, key: &str, value: &str) {
            std::fs::write(self.dir.join(key), value).unwrap();
        }

        fn get(&self, key: &str) -> Option<String> {
            let v = std::fs::read_to_string(self.dir.join(key)).ok()?;
            Some(v.trim().to_owned())
        }

        fn unplug(&self, gone: bool) {
            let flag = self.dir.join("unplugged");
            if gone {
                std::fs::write(flag, "").unwrap();
            } else {
                std::fs::remove_file(flag).unwrap();
            }
        }

        fn journal(&self) -> PathBuf {
            self.dir.join("journal.json")
        }

        fn guard(&self) -> Arc<FreeformSettingsGuard> {
            Arc::new(FreeformSettingsGuard::new(self.adb.clone(), self.journal()))
        }

        /// What the phone had before PC Mode, and nothing left to undo.
        fn assert_untouched(&self) {
            assert_eq!(self.get(FREEFORM).as_deref(), Some("0"));
            assert_eq!(self.get(FORCED), None);
            assert!(!Path::new(&self.journal()).exists());
        }

        fn assert_prepared(&self) {
            assert_eq!(self.get(FREEFORM).as_deref(), Some("1"));
            assert_eq!(self.get(FORCED).as_deref(), Some("0"));
            assert_eq!(load_journals(&self.journal()).len(), 1);
        }
    }

    impl Drop for FakePhone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    struct Host {
        guard: Arc<FreeformSettingsGuard>,
        serial: Serial,
        phase: Cell<PcModePhase>,
        log: Rc<RefCell<Vec<String>>>,
        messages: RefCell<Vec<String>>,
        hung_desktop: Cell<bool>,
    }

    impl Host {
        fn new(phone: &FakePhone) -> Rc<Host> {
            Rc::new(Host {
                guard: phone.guard(),
                serial: phone.serial.clone(),
                phase: Cell::new(PcModePhase::Idle),
                log: Rc::default(),
                messages: RefCell::default(),
                hung_desktop: Cell::new(false),
            })
        }

        fn note(&self, s: impl Into<String>) {
            self.log.borrow_mut().push(s.into());
        }

        async fn reach(&self, phase: PcModePhase) {
            for _ in 0..1000 {
                if self.phase.get() == phase {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            panic!("stuck in {:?}, not {phase:?}", self.phase.get());
        }
    }

    impl SessionHost for Host {
        fn phase(&self, event: PcModeEvent) {
            let next = self.phase.get().handling(event);
            if next != self.phase.replace(next) {
                self.note(match next {
                    PcModePhase::Idle => "idle",
                    PcModePhase::Preparing => "preparing",
                    PcModePhase::Launching => "launching",
                    PcModePhase::Running(_) => "running",
                    PcModePhase::Stopping => "stopping",
                });
            }
        }
        fn message(&self, text: String) {
            self.messages.borrow_mut().push(text);
        }
        fn prepare(&self) -> LocalFuture<'_, Result<(), String>> {
            Box::pin(async {
                let r = self.guard.prepare(&self.serial).await;
                r.map_err(|e| e.to_string())
            })
        }
        fn running(&self, d: VirtualDisplayInfo) {
            self.note(format!("desktop on {}", d.display_id));
        }
        fn resized(&self, d: VirtualDisplayInfo) {
            self.note(format!("resized {}x{}", d.width, d.height));
        }
        fn leaving(&self) -> LocalFuture<'_, ()> {
            self.note("actions done");
            Box::pin(async {})
        }
        fn close_desktop(&self, id: u32) -> LocalFuture<'_, ()> {
            self.note(format!("close desktop {id}"));
            Box::pin(async {
                if self.hung_desktop.get() {
                    std::future::pending::<()>().await;
                }
            })
        }
        fn restore(&self) -> LocalFuture<'_, SettingsRestoreOutcome> {
            self.note("restore");
            Box::pin(self.guard.restore(&self.serial))
        }
        fn sweep_phone(&self) -> LocalFuture<'_, ()> {
            self.note("sweep");
            Box::pin(async {})
        }
        fn sleep(&self, time: Duration) -> LocalFuture<'_, ()> {
            // Tests wait a hundredth of the real time.
            Box::pin(tokio::time::sleep(time / 100))
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Works,
        Silent,
        Fails,
        SlowStart,
    }

    struct Engine {
        mode: Mode,
        events: RefCell<Option<DisplayEvents>>,
        shown: Cell<u32>,
        log: Rc<RefCell<Vec<String>>>,
    }

    impl Engine {
        fn new(mode: Mode, host: &Host) -> Rc<Engine> {
            Rc::new(Engine {
                mode,
                events: RefCell::new(None),
                shown: Cell::new(0),
                log: Rc::clone(&host.log),
            })
        }
        fn send(&self, e: DisplayEvent) {
            if let DisplayEvent::Ready(d) = &e {
                self.shown.set(d.display_id);
            }
            self.events.borrow().as_ref().unwrap().send(e);
        }
    }

    impl DesktopDisplay for Engine {
        fn start(
            &self,
            start: DisplayStart,
            events: DisplayEvents,
        ) -> LocalFuture<'_, Result<(), String>> {
            assert_eq!(start.serial.as_str(), "PHONE1");
            *self.events.borrow_mut() = Some(events);
            self.log.borrow_mut().push("display on".into());
            Box::pin(async {
                match self.mode {
                    Mode::Fails => return Err("scrcpy is not installed".into()),
                    Mode::SlowStart => std::future::pending::<()>().await,
                    Mode::Works => self.send(DisplayEvent::Ready(INFO)),
                    Mode::Silent => {}
                }
                Ok(())
            })
        }
        fn resize(&self, width: u32, height: u32, dpi: u32) -> bool {
            let display_id = self.shown.get();
            self.send(DisplayEvent::Resized(VirtualDisplayInfo {
                width,
                height,
                dpi,
                display_id,
            }));
            true
        }
        fn stop(&self) -> LocalFuture<'_, ()> {
            self.log.borrow_mut().push("display off".into());
            Box::pin(async {})
        }
    }

    fn start(phone: &FakePhone) -> DisplayStart {
        DisplayStart {
            serial: phone.serial.clone(),
            plan: DesktopDisplayPlan {
                width: INFO.width,
                height: INFO.height,
                dpi: INFO.dpi,
                is_pixel_exact: true,
                window_x: 0,
                window_y: 0,
                window_width: 1536,
                window_height: 775,
                borderless: true,
                taskbar_frame: Default::default(),
            },
            options: DesktopOptions::default(),
        }
    }

    struct Session {
        phone: FakePhone,
        host: Rc<Host>,
        engine: Rc<Engine>,
        handle: SessionHandle,
        task: tokio::task::JoinHandle<SettingsRestoreOutcome>,
    }

    impl Session {
        /// Must run inside a `LocalSet`.
        fn begin(name: &str, mode: Mode) -> Session {
            let phone = FakePhone::new(name);
            let host = Host::new(&phone);
            let engine = Engine::new(mode, &host);
            let (handle, inbox) = channel();
            let (h, e, s) = (Rc::clone(&host), Rc::clone(&engine), start(&phone));
            let task = tokio::task::spawn_local(async move { run(&*h, &*e, s, inbox).await });
            Session {
                phone,
                host,
                engine,
                handle,
                task,
            }
        }
        fn log(&self) -> Vec<String> {
            self.host.log.borrow().clone()
        }
        async fn end(&mut self) -> SettingsRestoreOutcome {
            tokio::time::timeout(Duration::from_secs(20), &mut self.task)
                .await
                .expect("ends")
                .expect("no panic")
        }
    }

    async fn local<F: Future>(f: F) -> F::Output {
        tokio::task::LocalSet::new().run_until(f).await
    }

    #[tokio::test]
    async fn a_session_the_user_ends() {
        local(async {
            let mut s = Session::begin("user", Mode::Works);
            s.host.reach(PcModePhase::Running(INFO)).await;
            s.phone.assert_prepared();
            s.handle.stop(None);
            s.handle.stop(Some("a second click".into()));
            assert!(s.end().await.is_clean());
            s.phone.assert_untouched();
            assert_eq!(
                s.log(),
                [
                    "preparing",
                    "launching",
                    "display on",
                    "running",
                    "desktop on 42",
                    "stopping",
                    "actions done",
                    "close desktop 42",
                    "display off",
                    "restore",
                    "sweep",
                    "idle"
                ]
            );
            assert!(s.host.messages.borrow().is_empty());
            assert!(s.handle.is_over());
            // A late event of this session has nowhere to go.
            s.engine.send(DisplayEvent::Ready(INFO));
            assert_eq!(s.host.phase.get(), PcModePhase::Idle);
        })
        .await;
    }

    #[tokio::test]
    async fn stopped_while_preparing() {
        local(async {
            let mut s = Session::begin("preparing", Mode::Works);
            s.phone.set("slow", "");
            s.host.reach(PcModePhase::Preparing).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
            s.handle.stop(None);
            s.host.reach(PcModePhase::Stopping).await;
            assert!(s.end().await.is_clean());
            s.phone.assert_untouched();
            assert_eq!(s.log(), ["preparing", "stopping", "restore", "idle"]);
        })
        .await;
    }

    #[tokio::test]
    async fn stopped_while_the_display_starts() {
        local(async {
            let mut s = Session::begin("starting", Mode::SlowStart);
            s.host.reach(PcModePhase::Launching).await;
            s.handle.stop(None);
            assert!(s.end().await.is_clean());
            s.phone.assert_untouched();
            assert!(s.log().contains(&"display off".to_owned()));
        })
        .await;
    }

    #[tokio::test]
    async fn the_display_fails_or_never_comes() {
        local(async {
            let mut s = Session::begin("fails", Mode::Fails);
            assert!(s.end().await.is_clean());
            s.phone.assert_untouched();
            assert_eq!(*s.host.messages.borrow(), ["scrcpy is not installed"]);
            assert!(!s.log().contains(&"display off".to_owned()));

            let mut s = Session::begin("silent", Mode::Silent);
            assert!(s.end().await.is_clean());
            s.phone.assert_untouched();
            assert_eq!(*s.host.messages.borrow(), [NO_DISPLAY]);
            assert!(s.log().contains(&"display off".to_owned()));
        })
        .await;
    }

    #[tokio::test]
    async fn the_connection_comes_back_with_a_new_display() {
        local(async {
            let mut s = Session::begin("again", Mode::Works);
            s.host.reach(PcModePhase::Running(INFO)).await;
            let next = VirtualDisplayInfo {
                display_id: 43,
                ..INFO
            };
            s.engine.send(DisplayEvent::Ready(next));
            s.host.reach(PcModePhase::Running(next)).await;
            // A late size of the old display does not count.
            s.engine.send(DisplayEvent::Resized(INFO));
            s.handle.stop(None);
            assert!(s.end().await.is_clean());
            s.phone.assert_untouched();
            let log = s.log();
            assert!(log.contains(&"desktop on 43".to_owned()), "{log:?}");
            assert!(log.contains(&"close desktop 43".to_owned()), "{log:?}");
            assert!(!log.contains(&"close desktop 42".to_owned()), "{log:?}");
        })
        .await;
    }

    #[tokio::test]
    async fn the_engine_crashes() {
        local(async {
            let mut s = Session::begin("crash", Mode::Works);
            s.host.reach(PcModePhase::Running(INFO)).await;
            s.engine.send(DisplayEvent::Exited {
                message: Some("scrcpy stopped (exit status 1).".into()),
            });
            assert!(s.end().await.is_clean());
            s.phone.assert_untouched();
            let log = s.log();
            assert!(!log.contains(&"display off".to_owned()), "{log:?}");
            assert!(log.contains(&"sweep".to_owned()));
            assert_eq!(s.host.messages.borrow().len(), 1);
        })
        .await;
    }

    #[tokio::test]
    async fn the_phone_is_unplugged_and_comes_back() {
        local(async {
            let mut s = Session::begin("unplug", Mode::Works);
            s.host.reach(PcModePhase::Running(INFO)).await;
            s.phone.unplug(true);
            s.engine.send(DisplayEvent::Exited { message: None });
            assert_eq!(s.end().await, SettingsRestoreOutcome::Unreachable);
            assert!(s.host.guard.has_pending_restore(), "the journal is kept");
            s.phone.unplug(false);
            s.phone.assert_prepared();
            let again = s.host.guard.recover(&s.phone.serial).await;
            assert_eq!(again, Some(SettingsRestoreOutcome::Clean));
            s.phone.assert_untouched();
        })
        .await;
    }

    #[tokio::test]
    async fn another_phone_becomes_the_active_one() {
        local(async {
            // The caller stops the session and waits for its end; the first phone is put back
            // over its own serial while a session on another phone has its own guard entry.
            let mut s = Session::begin("switch", Mode::Works);
            s.host.reach(PcModePhase::Running(INFO)).await;
            s.handle
                .stop(Some("Conduit switched to another phone.".into()));
            let other = Serial::parse("PHONE2").unwrap();
            assert!(s.host.guard.prepare(&other).await.is_err(), "not this adb");
            assert!(s.end().await.is_clean());
            assert_eq!(s.phone.get(FREEFORM).as_deref(), Some("0"));
            assert_eq!(s.phone.get(FORCED), None);
            assert_eq!(s.host.messages.borrow().len(), 1);
        })
        .await;
    }

    #[tokio::test]
    async fn the_app_quits() {
        local(async {
            // The main loop is gone: the task is never polled again, quit restores by itself.
            let s = Session::begin("quit", Mode::Works);
            s.host.reach(PcModePhase::Running(INFO)).await;
            s.task.abort();
            assert!(s.host.guard.has_pending_restore());
            assert!(s.host.guard.restore(&s.phone.serial).await.is_clean());
            s.phone.assert_untouched();
            assert!(!s.host.guard.has_pending_restore());
        })
        .await;
    }

    #[tokio::test]
    async fn the_app_quits_while_preparing() {
        local(async {
            // The prepare goes on in the runtime although nobody waits for its result.
            let phone = FakePhone::new("quit-preparing");
            phone.set("slow", "");
            let guard = phone.guard();
            let (g, serial) = (Arc::clone(&guard), phone.serial.clone());
            let prepare = tokio::spawn(async move { g.prepare(&serial).await });
            tokio::time::sleep(Duration::from_millis(60)).await;
            assert!(!phone.journal().exists(), "nothing is journaled yet");
            assert!(guard.has_pending_restore(), "quit must wait all the same");
            assert!(guard.restore(&phone.serial).await.is_clean());
            assert!(prepare.await.unwrap().is_ok());
            phone.assert_untouched();
        })
        .await;
    }

    #[tokio::test]
    async fn the_app_crashes_and_starts_again() {
        local(async {
            let s = Session::begin("app-crash", Mode::Works);
            s.host.reach(PcModePhase::Running(INFO)).await;
            s.task.abort();
            s.phone.assert_prepared();
            let next_start = s.phone.guard();
            assert!(next_start.has_pending_restore());
            let r = next_start.recover(&s.phone.serial).await;
            assert_eq!(r, Some(SettingsRestoreOutcome::Clean));
            s.phone.assert_untouched();
        })
        .await;
    }

    #[tokio::test]
    async fn a_recovery_never_undoes_a_running_session() {
        let phone = FakePhone::new("recover");
        let guard = phone.guard();
        assert!(guard.prepare(&phone.serial).await.is_ok());
        assert_eq!(guard.recover(&phone.serial).await, None);
        phone.assert_prepared();
        assert!(guard.restore(&phone.serial).await.is_clean());
        phone.assert_untouched();
        assert_eq!(
            guard.recover(&phone.serial).await,
            Some(SettingsRestoreOutcome::Clean)
        );
    }

    #[tokio::test]
    async fn a_phone_that_hangs_does_not_keep_the_window_open() {
        local(async {
            let mut s = Session::begin("hung", Mode::Works);
            s.host.hung_desktop.set(true);
            s.host.reach(PcModePhase::Running(INFO)).await;
            s.handle.stop(None);
            assert!(s.end().await.is_clean());
            assert!(s.log().contains(&"display off".to_owned()));
        })
        .await;
    }

    #[tokio::test]
    async fn resizes_follow_the_view_and_skip_what_is_outdated() {
        local(async {
            let mut s = Session::begin("resize", Mode::Works);
            s.host.reach(PcModePhase::Running(INFO)).await;
            s.handle.resize(1920, 968, 150);
            s.handle.resize(1500, 900, 150);
            s.handle.resize(1400, 900, 150);
            s.handle.resize(1280, 800, 150);
            tokio::time::sleep(Duration::from_millis(50)).await;
            let info = VirtualDisplayInfo {
                width: 1280,
                height: 800,
                ..INFO
            };
            assert_eq!(s.host.phase.get(), PcModePhase::Running(info));
            // A resize right before the stop does not swallow it.
            s.handle.resize(1000, 700, 150);
            s.handle.stop(None);
            assert!(s.end().await.is_clean());
            let resized: Vec<_> = s
                .log()
                .into_iter()
                .filter(|l| l.starts_with("resized"))
                .collect();
            assert_eq!(resized, ["resized 1280x800"]);
        })
        .await;
    }

    #[tokio::test]
    async fn a_size_asked_for_before_the_display_is_there_counts() {
        local(async {
            let mut s = Session::begin("early", Mode::Silent);
            s.host.reach(PcModePhase::Launching).await;
            s.handle.resize(1500, 900, 150);
            tokio::time::sleep(Duration::from_millis(20)).await;
            s.engine.send(DisplayEvent::Ready(INFO));
            let info = VirtualDisplayInfo {
                width: 1500,
                height: 900,
                ..INFO
            };
            s.host.reach(PcModePhase::Running(info)).await;
            // The next display is built with the old size; the view has not changed.
            let next = VirtualDisplayInfo {
                display_id: 43,
                ..INFO
            };
            s.engine.send(DisplayEvent::Ready(next));
            s.host.reach(PcModePhase::Running(VirtualDisplayInfo { display_id: 43, ..info })).await;
            s.handle.stop(None);
            assert!(s.end().await.is_clean());
        })
        .await;
    }

    #[tokio::test]
    async fn nothing_was_changed_so_nothing_is_left_to_restore() {
        local(async {
            let phone = FakePhone::new("never");
            phone.unplug(true);
            let guard = phone.guard();
            assert_eq!(guard.restore(&phone.serial).await, SettingsRestoreOutcome::Clean);
            // The same for a session that cannot even prepare the phone.
            let mut s = Session::begin("never-session", Mode::Works);
            s.phone.unplug(true);
            assert!(s.end().await.is_clean());
            assert_eq!(s.host.messages.borrow().len(), 1, "only the real reason");
        })
        .await;
    }
}
