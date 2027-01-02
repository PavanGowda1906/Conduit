//! The shell thread: its hidden window, the tray icon, the hotkeys and power.

use super::media::{self, Notify};
use super::overlay::{Overlays, TIMED_OUT, WM_OVERLAY};
use super::{explorer, battery_of, chord, focus_of, launch, Card, Config, Focus, GenericToast, NowPlaying, Power, Report, Signal};
use crate::proc::wide;
use std::cell::RefCell;
use std::sync::{mpsc, Arc};
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{
    GetSystemPowerStatus, RegisterSuspendResumeNotification, SetThreadExecutionState, UnregisterSuspendResumeNotification, ES_CONTINUOUS,
    ES_SYSTEM_REQUIRED, SYSTEM_POWER_STATUS,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT};
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DispatchMessageW, GetCursorPos,
    GetMessageW, GetSystemMetrics, LoadIconW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, SetTimer, TrackPopupMenu, TranslateMessage, DEVICE_NOTIFY_WINDOW_HANDLE, HICON, IMAGE_ICON, LR_LOADFROMFILE, MF_GRAYED,
    MF_STRING, MSG, PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, SM_CXSMICON, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_COPYDATA, WM_DESTROY, WM_DISPLAYCHANGE, WM_HOTKEY, WM_MBUTTONUP, WM_NULL,
    WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// A second start looks for this window (`windows/runner/main.cpp`).
pub const CLASS: &str = "ConduitShell";
const WM_JOBS: u32 = WM_APP;
const WM_TRAY: u32 = WM_APP + 1;
/// NIN_KEYSELECT: the icon was chosen with the keyboard.
const KEY_SELECT: u32 = NIN_SELECT + 1;
const FOCUS_EVERY_MS: u32 = 2000;
const PATIENCE: Duration = Duration::from_secs(3);

type Job = Box<dyn FnOnce(&mut State) + Send>;

struct State {
    hwnd: isize,
    notify: Notify,
    jobs: mpsc::Receiver<Job>,
    taskbar_created: u32,
    config: Config,
    hotkeys: Vec<String>,
    tray: bool,
    icon: HICON,
    overlays: Overlays,
    controls: Option<media::Controls>,
    power: Power,
    focus: Focus,
    /// The badge is on the taskbar button that is there now.
    badged: bool,
    tasks: Option<Vec<explorer::Task>>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// `None` while the state is in use further up this thread's stack, or gone.
fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

fn tell(signal: Signal) {
    if let Some(notify) = with(|s| Arc::clone(&s.notify)) {
        notify(signal);
    }
}

fn load_icon(connected: bool) -> HICON {
    let name = if connected { "tray_connected.ico" } else { "tray_disconnected.ico" };
    let file = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join(r"data\flutter_assets\assets\tray").join(name)));
    // SAFETY: `path` ends in 0; 101 is the program's own icon (runner/resource.h), if it has one.
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON);
        let icon = file.map_or(std::ptr::null_mut(), |f| {
            let path = wide(&f.to_string_lossy());
            LoadImageW(std::ptr::null_mut(), path.as_ptr(), IMAGE_ICON, size, size, LR_LOADFROMFILE)
        });
        if icon.is_null() { LoadIconW(GetModuleHandleW(std::ptr::null()), 101 as *const u16) } else { icon }
    }
}

impl State {
    fn hwnd(&self) -> HWND {
        self.hwnd as HWND
    }

    fn icon_data(&self) -> NOTIFYICONDATAW {
        // SAFETY: a struct of numbers and arrays.
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = self.hwnd();
        d.uID = 1;
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = self.icon;
        for (to, c) in d.szTip[..127].iter_mut().zip(self.config.tooltip.encode_utf16()) {
            *to = c;
        }
        d
    }

    /// Adds the icon, or brings it up to date.
    fn refresh_tray(&mut self) {
        let mut d = self.icon_data();
        // SAFETY: a complete struct for our own window.
        unsafe {
            if self.tray && Shell_NotifyIconW(NIM_MODIFY, &d) != 0 {
                return;
            }
            self.tray = Shell_NotifyIconW(NIM_ADD, &d) != 0;
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
    }

    fn configure(&mut self, c: Config) -> Report {
        if c.badge != self.config.badge {
            self.badged = explorer::main_window().is_some_and(|w| explorer::set_badge(w, c.badge));
        }
        if c.tasks.is_some() && c.tasks != self.tasks {
            self.tasks = c.tasks.clone();
            explorer::set_jump_list(super::APP_ID, c.tasks.clone().unwrap_or_default());
        }
        let mut report = Report::default();
        for id in 0..self.hotkeys.len() {
            // SAFETY: registered by this thread for this window.
            unsafe { UnregisterHotKey(self.hwnd(), id as i32) };
        }
        self.hotkeys.clear();
        for h in &c.hotkeys {
            let id = self.hotkeys.len() as i32;
            // SAFETY: as above.
            let ok = chord::parse(&h.chord).is_some_and(|(mods, vk)| unsafe { RegisterHotKey(self.hwnd(), id, mods | MOD_NOREPEAT, vk) } != 0);
            if ok {
                self.hotkeys.push(h.action.clone());
                report.chords.push(h.chord.clone());
            } else {
                report.failed.push(h.action.clone());
            }
        }
        if self.icon.is_null() || c.connected != self.config.connected {
            let old = std::mem::replace(&mut self.icon, load_icon(c.connected));
            self.config = c;
            self.refresh_tray();
            // SAFETY: the tray has the new one.
            unsafe { DestroyIcon(old) };
        } else {
            self.config = c;
            self.refresh_tray();
        }
        report.tray = self.tray;
        report
    }

    fn read_power(&mut self, suspended: bool) -> Power {
        // SAFETY: fills the struct it is given.
        let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        let ok = unsafe { GetSystemPowerStatus(&mut s) } != 0;
        let (on_battery, percent) = if ok { battery_of(s.ACLineStatus, s.BatteryFlag, s.BatteryLifePercent) } else { (false, None) };
        self.power = Power { suspended, on_battery, percent, kept_awake: self.power.kept_awake };
        self.power
    }

    /// Hiding the window takes its taskbar button away, and the badge with it.
    fn keep_badge(&mut self) {
        if self.config.badge == explorer::Badge::None {
            return;
        }
        let window = explorer::main_window().filter(|w| explorer::is_visible(*w));
        match window {
            Some(w) if !self.badged => self.badged = explorer::set_badge(w, self.config.badge),
            Some(_) => {}
            None => self.badged = false,
        }
    }

    fn read_focus(&mut self) -> Option<Focus> {
        let mut state = 0;
        // SAFETY: writes one number.
        let ok = unsafe { SHQueryUserNotificationState(&mut state) } >= 0;
        let now = if ok { focus_of(state, media::do_not_disturb()) } else { Focus::Unknown };
        (std::mem::replace(&mut self.focus, now) != now).then_some(now)
    }

    fn keep_awake(&mut self, on: bool) {
        // SAFETY: a request of this thread; it ends with the thread.
        unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
        self.power.kept_awake = on;
        (self.notify)(Signal::Power(self.power));
    }

    fn now_playing(&mut self, p: Option<NowPlaying>) -> bool {
        let Some(p) = p else {
            self.controls = None;
            return true;
        };
        if self.controls.is_none() {
            self.controls = media::Controls::new(self.hwnd, &self.notify).ok();
        }
        self.controls.as_mut().is_some_and(|c| c.show(&p).is_ok())
    }
}

/// The menu runs its own message loop: the state must not be held while it is open.
unsafe fn menu(hwnd: HWND) {
    let Some(items) = with(|s| s.config.menu.clone()) else { return };
    let m = CreatePopupMenu();
    for (i, item) in items.iter().enumerate() {
        // "&" would underline the next letter.
        let label = wide(&item.label.replace('&', "&&"));
        AppendMenuW(m, MF_STRING | if item.enabled { 0 } else { MF_GRAYED }, i + 1, label.as_ptr());
    }
    let mut at = POINT { x: 0, y: 0 };
    GetCursorPos(&mut at);
    // Without these two the menu stays open when the user clicks elsewhere (documented).
    SetForegroundWindow(hwnd);
    let picked = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, 0, hwnd, std::ptr::null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(m);
    if let Some(item) = usize::try_from(picked).ok().and_then(|n| n.checked_sub(1)).and_then(|i| items.get(i)) {
        tell(Signal::Menu(item.id.clone()));
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_JOBS => {
            while let Some(Some(job)) = with(|s| s.jobs.try_recv().ok()) {
                with(job);
            }
            return 0;
        }
        WM_TRAY => {
            match (lparam & 0xFFFF) as u32 {
                NIN_SELECT | KEY_SELECT => tell(Signal::TrayClick(0)),
                WM_CONTEXTMENU => menu(hwnd),
                WM_MBUTTONUP => tell(Signal::TrayClick(2)),
                _ => {}
            }
            return 0;
        }
        WM_OVERLAY => {
            let from = wparam as isize;
            if lparam == TIMED_OUT {
                with(|s| s.overlays.close(|_, h| h == from));
            } else if let Some(Some((id, action))) = with(|s| s.overlays.clicked(from, lparam as usize)) {
                tell(Signal::Overlay { id, action });
            }
            return 0;
        }
        WM_HOTKEY => {
            if let Some(Some(action)) = with(|s| s.hotkeys.get(wparam).cloned()) {
                tell(Signal::Hotkey(action));
            }
            return 0;
        }
        WM_COPYDATA => {
            let d = &*(lparam as *const COPYDATASTRUCT);
            if d.dwData != launch::COPY_TAG {
                return 0;
            }
            let data = if d.lpData.is_null() { &[][..] } else { std::slice::from_raw_parts(d.lpData.cast::<u8>(), d.cbData as usize) };
            launch::received(data).into_iter().for_each(tell);
            return 1;
        }
        WM_POWERBROADCAST => {
            let suspended = match wparam as u32 {
                PBT_APMSUSPEND => true,
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMPOWERSTATUSCHANGE => false,
                _ => return 1,
            };
            let change = with(|s| {
                let was = s.power;
                Some(s.read_power(suspended)).filter(|now| *now != was)
            });
            if let Some(Some(p)) = change {
                tell(Signal::Power(p));
            }
            return 1;
        }
        WM_TIMER => {
            if let Some(Some(f)) = with(State::read_focus) {
                tell(Signal::Focus(f));
            }
            with(State::keep_badge);
            return 0;
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            with(|s| s.overlays.arrange());
        }
        // Only `Shell::drop` ends this window.
        WM_CLOSE => return 0,
        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }
        // Explorer started again: it forgot the icon.
        m if with(|s| s.taskbar_created == m) == Some(true) => {
            with(|s| {
                s.tray = false;
                s.badged = false;
                s.refresh_tray();
            });
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn run(notify: Notify, jobs: mpsc::Receiver<Job>, ready: mpsc::Sender<Option<isize>>) {
    // SAFETY: one window on this thread, destroyed before the thread ends; every pointer outlives its call.
    unsafe {
        let com = CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) >= 0;
        let (class, created) = (wide(CLASS), wide("TaskbarCreated"));
        let module = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        // Top level, not message-only: those get no broadcasts (Explorer, power).
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), module, std::ptr::null());
        if hwnd.is_null() {
            let _ = ready.send(None);
            return;
        }
        let mut state = State {
            hwnd: hwnd as isize,
            notify,
            jobs,
            taskbar_created: RegisterWindowMessageW(created.as_ptr()),
            config: Config::default(),
            hotkeys: Vec::new(),
            tray: false,
            icon: std::ptr::null_mut(),
            overlays: Overlays::default(),
            controls: None,
            power: Power::default(),
            focus: Focus::Unknown,
            badged: false,
            tasks: None,
        };
        state.read_power(false);
        state.read_focus();
        STATE.with(|s| *s.borrow_mut() = Some(state));
        let power = RegisterSuspendResumeNotification(hwnd.cast(), DEVICE_NOTIFY_WINDOW_HANDLE);
        SetTimer(hwnd, 1, FOCUS_EVERY_MS, None);
        let _ = ready.send(Some(hwnd as isize));
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if power != 0 {
            UnregisterSuspendResumeNotification(power);
        }
        STATE.with(|s| s.borrow_mut().take());
        if com {
            CoUninitialize();
        }
    }
}

/// The running shell thread. Dropping it takes everything off the screen again.
pub struct Shell {
    hwnd: isize,
    jobs: mpsc::Sender<Job>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Shell {
    /// `on_signal` runs on the shell thread and on Windows' media threads: it must not block.
    pub fn start(on_signal: impl Fn(Signal) + Send + Sync + 'static) -> Option<Self> {
        let (jobs, rx) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        let notify: Notify = Arc::new(on_signal);
        let thread = std::thread::Builder::new().name("conduit-shell".into()).spawn(move || run(notify, rx, ready)).ok()?;
        let hwnd = started.recv_timeout(PATIENCE).ok().flatten()?;
        Some(Self { hwnd, jobs, thread: Some(thread) })
    }

    fn ask<R: Send + 'static>(&self, f: impl FnOnce(&mut State) -> R + Send + 'static) -> Option<R> {
        let (tx, rx) = mpsc::channel();
        let job: Job = Box::new(move |s| {
            let _ = tx.send(f(s));
        });
        self.jobs.send(job).ok()?;
        // SAFETY: a message without pointers to our own window.
        unsafe { PostMessageW(self.hwnd as HWND, WM_JOBS, 0, 0) };
        rx.recv_timeout(PATIENCE).ok()
    }

    pub fn configure(&self, c: Config) -> Report {
        self.ask(|s| s.configure(c)).unwrap_or_default()
    }

    pub fn show(&self, c: Card) -> bool {
        self.ask(|s| s.overlays.show(s.hwnd, c)).unwrap_or(false)
    }

    /// `false` when it is no longer on the screen.
    pub fn update(&self, c: Card) -> bool {
        self.ask(|s| s.overlays.has(&c.id) && s.overlays.show(s.hwnd, c)).unwrap_or(false)
    }

    /// One pop-up, or all.
    pub fn dismiss(&self, id: Option<String>) {
        self.ask(move |s| s.overlays.close(|i, _| id.as_deref().is_none_or(|id| id == i)));
    }

    /// Only while something of the phone is on the screen.
    pub fn keep_awake(&self, on: bool) {
        self.ask(move |s| {
            if s.power.kept_awake != on {
                s.keep_awake(on);
            }
        });
    }

    pub fn state(&self) -> Option<(Power, Focus)> {
        self.ask(|s| (s.power, s.focus))
    }

    /// What the Windows media controls show; `None` takes it away.
    pub fn now_playing(&self, p: Option<NowPlaying>) -> bool {
        self.ask(|s| s.now_playing(p)).unwrap_or(false)
    }

    pub fn toast(&self, kind: GenericToast) -> bool {
        self.ask(move |s| media::toast(kind, &s.notify).is_ok()).unwrap_or(false)
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.ask(|s| {
            s.overlays.close(|_, _| true);
            s.controls = None;
            media::clear_toasts();
            s.configure(Config::default());
            if s.tray {
                // SAFETY: our own icon and window.
                unsafe { Shell_NotifyIconW(NIM_DELETE, &s.icon_data()) };
                s.tray = false;
            }
            unsafe { DestroyIcon(s.icon) };
            // Posted, because destroying the window here would call back into this state.
            s.icon = std::ptr::null_mut();
        });
        let (jobs, hwnd) = (self.jobs.clone(), self.hwnd);
        let _ = jobs.send(Box::new(|_| unsafe { PostQuitMessage(0) }));
        // SAFETY: as in `ask`.
        unsafe { PostMessageW(hwnd as HWND, WM_JOBS, 0, 0) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ActionKind, CardAction, Colors, Corner, Hotkey, MediaKey};
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowLongPtrW, IsWindowVisible, SendMessageW, GWL_EXSTYLE, WM_LBUTTONUP, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
    };

    fn card(id: &str, timeout_ms: Option<u32>) -> Card {
        let c = Colors { surface: 0x202124, text: 0xFFFFFF, muted: 0xC0C0C0, primary: 0xA8C7FA, on_primary: 0x062E6F, secondary: 0x3C4043, on_secondary: 0xFFFFFF, outline: 0x5F6368 };
        let action = |id: &str, kind| CardAction { id: id.into(), label: id.into(), kind };
        Card {
            id: id.into(),
            app: "Example".into(),
            title: "Made-up title".into(),
            body: "Made-up text that is long enough to need more than one line on a card of this width, and then some.".into(),
            actions: vec![action("copyOtp", ActionKind::Primary), action("dismiss", ActionKind::Dismiss)],
            timeout_ms,
            corner: Corner::TopRight,
            colors: c,
        }
    }

    /// One test: the shell window and the tray belong to the whole session. Shows made-up pop-ups for a moment.
    #[test]
    fn the_shell_thread_end_to_end() {
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let shell = Shell::start(move |s| {
            let _ = tx.lock().map(|t| t.send(s));
        })
        .expect("started");
        let next = |want: fn(&Signal) -> bool| {
            let end = std::time::Instant::now() + Duration::from_secs(4);
            loop {
                let s = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())).expect("a signal");
                if want(&s) {
                    return s;
                }
            }
        };

        // A chord is refused the second time, and given back.
        let key = |a: &str, c: &str| Hotkey { action: a.into(), chord: c.into() };
        let keys = vec![key("one", "Ctrl+Alt+Shift+Win+F22"), key("two", "Ctrl+Alt+Shift+Win+F22"), key("bad", "M")];
        let config = Config { hotkeys: keys, ..Config::default() };
        for _ in 0..2 {
            assert_eq!(shell.configure(config.clone()).failed, ["two", "bad"]);
        }
        unsafe { PostMessageW(shell.hwnd as HWND, WM_HOTKEY, 0, 0) };
        assert_eq!(next(|s| matches!(s, Signal::Hotkey(_))), Signal::Hotkey("one".into()));

        // A second start.
        let send = |tag, text: &[u8]| {
            let d = COPYDATASTRUCT { dwData: tag, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
            unsafe { SendMessageW(shell.hwnd as HWND, WM_COPYDATA, 0, &d as *const _ as LPARAM) }
        };
        assert_eq!(send(1, b"--open=files"), 0);
        assert_eq!(send(launch::COPY_TAG, b"--open=files"), 1);
        assert_eq!(next(|s| matches!(s, Signal::Launch(_))), Signal::Launch(vec!["--open=files".into()]));

        // Pop-ups: no focus taken, no taskbar button, and a click says which button.
        let before = unsafe { GetForegroundWindow() };
        assert!(!shell.update(card("a", None)), "nothing to update yet");
        assert!(shell.show(card("a", None)) && shell.update(card("a", None)) && shell.show(card("b", Some(1000))));
        let first = || shell.ask(|s| s.overlays.first()).flatten();
        let b = first().expect("b is the newest") as HWND;
        unsafe {
            let style = GetWindowLongPtrW(b, GWL_EXSTYLE) as u32;
            assert_eq!(style & (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST), WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
            assert!(IsWindowVisible(b) != 0);
            assert!(GetForegroundWindow() != b && (GetForegroundWindow() == before || before.is_null() || GetForegroundWindow() != shell.hwnd as HWND));
        }
        // "b" times out by itself, "a" stays.
        std::thread::sleep(Duration::from_millis(1400));
        let a = first().expect("a stays");
        assert!(a != b as isize && shell.ask(|s| !s.overlays.has("b")).unwrap_or(false));
        let scale = shell.ask(|_| super::super::overlay::scale_for_tests()).unwrap_or(1.0);
        let cross = ((368.0 - 24.0) * scale) as isize | ((22.0 * scale) as isize) << 16;
        unsafe { PostMessageW(a as HWND, WM_LBUTTONUP, 0, cross) };
        assert_eq!(next(|s| matches!(s, Signal::Overlay { .. })), Signal::Overlay { id: "a".into(), action: "dismiss".into() });
        shell.dismiss(None);
        assert_eq!(first(), None);

        // Awake only while asked.
        shell.keep_awake(true);
        assert!(matches!(next(|s| matches!(s, Signal::Power(_))), Signal::Power(p) if p.kept_awake));
        shell.keep_awake(false);
        assert_eq!(shell.state().map(|(p, _)| p.kept_awake), Some(false));

        // Media controls: made-up song, gone again at once.
        let song = NowPlaying { title: "Made-up".into(), artist: String::new(), album: String::new(), artwork: None, playing: false, can_next: true, can_previous: false, can_seek: true, position_ms: Some(1000), duration_ms: Some(5000) };
        println!("media controls available: {}", shell.now_playing(Some(song)));
        shell.now_playing(None);
        let _ = MediaKey::Play;

        let t = std::time::Instant::now();
        drop(shell);
        assert!(t.elapsed() < Duration::from_secs(2), "it ends at once");
    }
}
