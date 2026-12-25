//! For the tests: a portal made of zbus objects, on a private connection: no bus daemon, no desktop
//! and no question.

use super::portal::{PATH, REQUEST, SESSION};
use std::collections::HashMap;
use std::future::Future;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::Connection;
use zvariant::{OwnedObjectPath, OwnedValue, Value};

/// Every test ends, also when somebody never answers: a stuck one holds up every build after it.
pub async fn within<T>(test: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), test).await.expect("this test hangs")
}

/// What the user, or the desktop, does with the question.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Then {
    #[default]
    Yes,
    No,
    /// The portal ends the request in "some other way".
    Fails,
    /// The desktop closes the session while the question is open.
    Closes,
    /// Nobody answers.
    Silence,
}

pub struct World {
    pub then: Then,
    pub version: u32,
    pub types: u32,
    /// What the user leaves ticked in the question about remote control: 1 keyboard, 2 pointer.
    pub devices: u32,
    pub shows: bool,
    /// What was called, in order.
    pub did: Vec<&'static str>,
    /// The options of `SelectSources` and `SelectDevices`.
    pub asked: HashMap<String, OwnedValue>,
    pub asked_devices: HashMap<String, OwnedValue>,
    /// What reached the desktop as input.
    pub input: Vec<String>,
    /// Input is refused, as after the end of the session.
    pub refuses: bool,
    /// How long each input takes.
    pub slow: Duration,
}

impl World {
    pub fn new(then: Then) -> World {
        World {
            then,
            version: 5,
            types: 7,
            devices: 3,
            shows: true,
            did: Vec::new(),
            asked: HashMap::new(),
            asked_devices: HashMap::new(),
            input: Vec::new(),
            refuses: false,
            slow: Duration::ZERO,
        }
    }
}

pub type Shared = Arc<Mutex<World>>;

pub fn did(w: &Shared) -> Vec<&'static str> {
    w.lock().unwrap().did.clone()
}

fn note(w: &Shared, what: &'static str) {
    w.lock().unwrap().did.push(what);
}

struct ScreenCast(Shared);
struct RemoteDesktop(Shared);
struct Closes(Shared, &'static str);
struct Session(Closes);

#[zbus::interface(name = "org.freedesktop.portal.Request")]
impl Closes {
    fn close(&self) {
        note(&self.0, self.1);
    }
}

#[zbus::interface(name = "org.freedesktop.portal.Session")]
impl Session {
    fn close(&self) {
        self.0.close();
    }
}

type Results<'a> = HashMap<&'a str, Value<'a>>;

/// Opens a request, not where the caller would guess, and answers it before the call returns.
async fn answer(w: &Shared, conn: &Connection, code: Option<u32>, results: Results<'_>) -> OwnedObjectPath {
    let n = did(w).len();
    let path = OwnedObjectPath::try_from(format!("{PATH}/request/somewhere/r{n}")).unwrap();
    conn.object_server().at(&path, Closes(Arc::clone(w), "question closed")).await.unwrap();
    // Somebody else's answer is not ours.
    conn.emit_signal(None::<&str>, format!("{PATH}/request/other/r1"), REQUEST, "Response", &(1u32, Results::new())).await.unwrap();
    if let Some(code) = code {
        conn.emit_signal(None::<&str>, &path, REQUEST, "Response", &(code, results)).await.unwrap();
    }
    path
}

fn session_path() -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!("{PATH}/session/0/s1")).unwrap()
}

async fn open(w: &Shared, conn: &Connection, options: &HashMap<String, OwnedValue>, what: &'static str) -> OwnedObjectPath {
    assert!(options.contains_key("session_handle_token") && options.contains_key("handle_token"));
    note(w, what);
    conn.object_server().at(session_path(), Session(Closes(Arc::clone(w), "session closed"))).await.unwrap();
    answer(w, conn, Some(0), HashMap::from([("session_handle", Value::from(session_path().as_str().to_owned()))])).await
}

/// The question is on the screen.
async fn ask(w: &Shared, conn: &Connection, what: &'static str, mut yes: Results<'_>) -> OwnedObjectPath {
    note(w, what);
    let (then, shows) = {
        let w = w.lock().unwrap();
        (w.then, w.shows)
    };
    match then {
        Then::Yes => {
            if shows {
                let info = HashMap::from([
                    ("position", Value::from((1000i32, 100i32))),
                    ("size", Value::from((800i32, 400i32))),
                    ("source_type", Value::from(1u32)),
                    ("mapping_id", Value::from("x")),
                ]);
                yes.insert("streams", Value::from(vec![(42u32, info)]));
            }
            yes.insert("restore_token", Value::from("next"));
            answer(w, conn, Some(0), yes).await
        }
        Then::No => answer(w, conn, Some(1), HashMap::new()).await,
        Then::Fails => answer(w, conn, Some(2), HashMap::new()).await,
        Then::Silence => answer(w, conn, None, HashMap::new()).await,
        Then::Closes => {
            let path = answer(w, conn, None, HashMap::new()).await;
            closes(conn).await;
            path
        }
    }
}

#[zbus::interface(name = "org.freedesktop.portal.ScreenCast")]
impl ScreenCast {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        self.0.lock().unwrap().version
    }

    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        self.0.lock().unwrap().types
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        3
    }

    async fn create_session(&self, options: HashMap<String, OwnedValue>, #[zbus(connection)] conn: &Connection) -> OwnedObjectPath {
        open(&self.0, conn, &options, "session").await
    }

    async fn select_sources(&self, session: OwnedObjectPath, options: HashMap<String, OwnedValue>, #[zbus(connection)] conn: &Connection) -> OwnedObjectPath {
        assert_eq!(session, session_path());
        note(&self.0, "sources");
        self.0.lock().unwrap().asked = options;
        answer(&self.0, conn, Some(0), HashMap::new()).await
    }

    async fn start(&self, session: OwnedObjectPath, _parent: String, _options: HashMap<String, OwnedValue>, #[zbus(connection)] conn: &Connection) -> OwnedObjectPath {
        assert_eq!(session, session_path());
        ask(&self.0, conn, "question", HashMap::new()).await
    }

    #[zbus(name = "OpenPipeWireRemote")]
    fn open_pipe_wire_remote(&self, session: OwnedObjectPath, _options: HashMap<String, OwnedValue>) -> zvariant::OwnedFd {
        assert_eq!(session, session_path());
        note(&self.0, "pipewire");
        let (mut here, there) = std::os::unix::net::UnixStream::pair().unwrap();
        here.write_all(b"pw").unwrap();
        OwnedFd::from(there).into()
    }
}

impl RemoteDesktop {
    async fn arrives(&self, session: &OwnedObjectPath, what: String) -> zbus::fdo::Result<()> {
        assert_eq!(*session, session_path());
        let slow = self.0.lock().unwrap().slow;
        tokio::time::sleep(slow).await;
        let mut w = self.0.lock().unwrap();
        if w.refuses {
            // Some desktops name what they refuse.
            return Err(zbus::fdo::Error::AccessDenied(format!("no {what}")));
        }
        w.input.push(what);
        Ok(())
    }
}

type Opts = HashMap<String, OwnedValue>;

#[zbus::interface(name = "org.freedesktop.portal.RemoteDesktop")]
impl RemoteDesktop {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        // It is two where screen sharing is five.
        self.0.lock().unwrap().version.saturating_sub(3)
    }

    #[zbus(property)]
    fn available_device_types(&self) -> u32 {
        self.0.lock().unwrap().types
    }

    async fn create_session(&self, options: Opts, #[zbus(connection)] conn: &Connection) -> OwnedObjectPath {
        open(&self.0, conn, &options, "control session").await
    }

    async fn select_devices(&self, session: OwnedObjectPath, options: Opts, #[zbus(connection)] conn: &Connection) -> OwnedObjectPath {
        assert_eq!(session, session_path());
        note(&self.0, "devices");
        self.0.lock().unwrap().asked_devices = options;
        answer(&self.0, conn, Some(0), HashMap::new()).await
    }

    async fn start(&self, session: OwnedObjectPath, _parent: String, _options: Opts, #[zbus(connection)] conn: &Connection) -> OwnedObjectPath {
        assert_eq!(session, session_path());
        let devices = self.0.lock().unwrap().devices;
        ask(&self.0, conn, "control question", HashMap::from([("devices", Value::from(devices))])).await
    }

    async fn notify_pointer_motion(&self, s: OwnedObjectPath, _o: Opts, dx: f64, dy: f64) -> zbus::fdo::Result<()> {
        self.arrives(&s, format!("move {dx} {dy}")).await
    }

    async fn notify_pointer_motion_absolute(&self, s: OwnedObjectPath, _o: Opts, stream: u32, x: f64, y: f64) -> zbus::fdo::Result<()> {
        self.arrives(&s, format!("to {stream} {x} {y}")).await
    }

    async fn notify_pointer_button(&self, s: OwnedObjectPath, _o: Opts, button: i32, state: u32) -> zbus::fdo::Result<()> {
        self.arrives(&s, format!("button {button:#x} {state}")).await
    }

    async fn notify_pointer_axis(&self, s: OwnedObjectPath, _o: Opts, dx: f64, dy: f64) -> zbus::fdo::Result<()> {
        self.arrives(&s, format!("axis {dx} {dy}")).await
    }

    async fn notify_keyboard_keycode(&self, s: OwnedObjectPath, _o: Opts, code: i32, state: u32) -> zbus::fdo::Result<()> {
        self.arrives(&s, format!("key {code} {state}")).await
    }

    async fn notify_keyboard_keysym(&self, s: OwnedObjectPath, _o: Opts, sym: i32, state: u32) -> zbus::fdo::Result<()> {
        self.arrives(&s, format!("sym {sym:#x} {state}")).await
    }
}

/// The desktop's own "stop sharing".
pub async fn closes(conn: &Connection) {
    conn.emit_signal(None::<&str>, session_path(), SESSION, "Closed", &(Results::new(),)).await.unwrap();
}

/// The portal's end of the line, and Conduit's.
pub async fn line(world: Option<&Shared>) -> (Connection, Connection) {
    let (a, b) = tokio::net::UnixStream::pair().unwrap();
    let mut server = zbus::connection::Builder::unix_stream(a).server(zbus::Guid::generate()).unwrap().p2p();
    if let Some(w) = world {
        server = server.serve_at(PATH, ScreenCast(Arc::clone(w))).unwrap();
        server = server.serve_at(PATH, RemoteDesktop(Arc::clone(w))).unwrap();
    }
    // Calls that nobody answers end, too.
    let client = zbus::connection::Builder::unix_stream(b).p2p().method_timeout(Duration::from_secs(5));
    let (server, client) = tokio::try_join!(server.build(), client.build()).unwrap();
    // Calls to what is not there are answered, as a bus does.
    let _ = server.object_server();
    (server, client)
}
