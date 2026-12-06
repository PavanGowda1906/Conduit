//! System hotkeys (the Mac app's Carbon hot keys for Mirror Mode / PC Mode): Windows
//! `RegisterHotKey` on a dedicated thread with its own message loop; X11 / XWayland key grabs on
//! Linux (`linux_x11::Grabber`). No-op elsewhere.

use std::sync::mpsc;

/// Modifier bits (match Windows `MOD_*`).
pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

pub enum Command {
    Register { id: i32, modifiers: u32, vk: u32, reply: mpsc::Sender<bool> },
    Unregister { id: i32 },
}

/// A running hotkey thread: send commands, receive pressed ids.
pub struct Hotkeys {
    #[cfg(windows)]
    commands: mpsc::Sender<Command>,
    #[cfg(windows)]
    thread_id: u32,
    #[cfg(target_os = "linux")]
    grabber: crate::linux_x11::Grabber,
}

impl Hotkeys {
    /// Starts the thread; `on_press(id)` runs on it for every WM_HOTKEY.
    pub fn start(on_press: impl Fn(i32) + Send + 'static) -> Option<Self> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::GetCurrentThreadId;
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT};
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, PeekMessageW, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY};

            let (tx, rx) = mpsc::channel::<Command>();
            let (tid_tx, tid_rx) = mpsc::channel::<u32>();
            std::thread::Builder::new()
                .name("conduit-hotkeys".into())
                .spawn(move || {
                    // SAFETY: plain Win32 calls on this thread with a zeroed MSG out-parameter.
                    unsafe {
                        let mut msg: MSG = std::mem::zeroed();
                        // Create the thread's message queue before publishing the thread id.
                        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                        let _ = tid_tx.send(GetCurrentThreadId());
                        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                            if msg.message == WM_HOTKEY {
                                on_press(msg.wParam as i32);
                            } else if msg.message == WM_APP {
                                while let Ok(cmd) = rx.try_recv() {
                                    match cmd {
                                        Command::Register { id, modifiers, vk, reply } => {
                                            let ok = RegisterHotKey(std::ptr::null_mut(), id, modifiers | MOD_NOREPEAT, vk) != 0;
                                            let _ = reply.send(ok);
                                        }
                                        Command::Unregister { id } => {
                                            UnregisterHotKey(std::ptr::null_mut(), id);
                                        }
                                    }
                                }
                            }
                        }
                    }
                })
                .ok()?;
            let thread_id = tid_rx.recv().ok()?;
            Some(Self { commands: tx, thread_id })
        }
        #[cfg(target_os = "linux")]
        {
            crate::linux_x11::Grabber::start(on_press).map(|grabber| Self { grabber })
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = on_press;
            None
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn send(&self, cmd: Command) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_APP};
            if self.commands.send(cmd).is_ok() {
                // SAFETY: posts a no-payload message to our own hotkey thread.
                unsafe {
                    PostThreadMessageW(self.thread_id, WM_APP, 0, 0);
                }
            }
        }
        #[cfg(not(windows))]
        let _ = cmd;
    }

    /// Registers `modifiers + vk` as hotkey `id`; false when another app owns the combination.
    pub fn register(&self, id: i32, modifiers: u32, vk: u32) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.grabber.register(id, modifiers, vk)
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.register_via_thread(id, modifiers, vk)
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn register_via_thread(&self, id: i32, modifiers: u32, vk: u32) -> bool {
        let (reply, rx) = mpsc::channel();
        self.send(Command::Register { id, modifiers, vk, reply });
        rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(false)
    }

    pub fn unregister(&self, id: i32) {
        #[cfg(target_os = "linux")]
        self.grabber.unregister(id);
        #[cfg(not(target_os = "linux"))]
        self.send(Command::Unregister { id });
    }
}

/// Process id owning the foreground window (to scope hotkeys to the scrcpy window); 0 if unknown.
pub fn foreground_process_id() -> u32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
        // SAFETY: read-only queries; a null HWND yields pid 0.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return 0;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            pid
        }
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux_x11::foreground_process_id()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        0
    }
}
