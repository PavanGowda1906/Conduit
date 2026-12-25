//! A portal made of zbus objects, on a private connection: no bus daemon, no desktop and no question.

use super::*;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use zvariant::OwnedValue;

/// What the user, or the desktop, does with the question.
#[derive(Clone, Copy, Default, PartialEq)]
enum Then {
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

struct World {
    then: Then,
    version: u32,
    types: u32,
    /// What was called, in order.
    did: Vec<&'static str>,
    /// The options of `SelectSources`.
    asked: HashMap<String, OwnedValue>,
}

impl World {
    fn new(then: Then) -> World {
        World { then, version: 5, types: 7, did: Vec::new(), asked: HashMap::new() }
    }
}

type Shared = Arc<Mutex<World>>;

fn did(w: &Shared) -> Vec<&'static str> {
    w.lock().unwrap().did.clone()
}

struct Portal(Shared);
struct Closes(Shared, &'static str);
struct Session(Closes);

#[zbus::interface(name = "org.freedesktop.portal.Request")]
impl Closes {
    fn close(&self) {
        self.0.lock().unwrap().did.push(self.1);
    }
}

#[zbus::interface(name = "org.freedesktop.portal.Session")]
impl Session {
    fn close(&self) {
        self.0.close();
    }
}

impl Portal {
    fn note(&self, what: &'static str) {
        self.0.lock().unwrap().did.push(what);
    }

    /// Opens a request, not where the caller would guess, and answers it before the call returns.
    async fn answer(&self, conn: &Connection, code: Option<u32>, results: HashMap<&str, Value<'_>>) -> OwnedObjectPath {
        let n = did(&self.0).len();
        let path = OwnedObjectPath::try_from(format!("{PATH}/request/somewhere/r{n}")).unwrap();
        conn.object_server().at(&path, Closes(Arc::clone(&self.0), "question closed")).await.unwrap();
        // Somebody else's answer is not ours.
        conn.emit_signal(None::<&str>, format!("{PATH}/request/other/r1"), REQUEST, "Response", &(1u32, HashMap::<&str, Value<'_>>::new()))
            .await
            .unwrap();
        if let Some(code) = code {
            conn.emit_signal(None::<&str>, &path, REQUEST, "Response", &(code, results)).await.unwrap();
        }
        path
    }
}

fn session_path() -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!("{PATH}/session/0/s1")).unwrap()
}

#[zbus::interface(name = "org.freedesktop.portal.ScreenCast")]
impl Portal {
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
        assert!(options.contains_key("session_handle_token") && options.contains_key("handle_token"));
        self.note("session");
        conn.object_server().at(session_path(), Session(Closes(Arc::clone(&self.0), "session closed"))).await.unwrap();
        self.answer(conn, Some(0), HashMap::from([("session_handle", Value::from(session_path().as_str().to_owned()))])).await
    }

    async fn select_sources(&self, session: OwnedObjectPath, options: HashMap<String, OwnedValue>, #[zbus(connection)] conn: &Connection) -> OwnedObjectPath {
        assert_eq!(session, session_path());
        self.note("sources");
        self.0.lock().unwrap().asked = options;
        self.answer(conn, Some(0), HashMap::new()).await
    }

    async fn start(&self, session: OwnedObjectPath, _parent: String, _options: HashMap<String, OwnedValue>, #[zbus(connection)] conn: &Connection) -> OwnedObjectPath {
        assert_eq!(session, session_path());
        self.note("question");
        let then = self.0.lock().unwrap().then;
        match then {
            Then::Yes => {
                let info = HashMap::from([
                    ("position", Value::from((1000i32, 100i32))),
                    ("size", Value::from((800i32, 400i32))),
                    ("source_type", Value::from(1u32)),
                    ("mapping_id", Value::from("x")),
                ]);
                let streams = vec![(42u32, info)];
                self.answer(conn, Some(0), HashMap::from([("streams", Value::from(streams)), ("restore_token", Value::from("next"))])).await
            }
            Then::No => self.answer(conn, Some(1), HashMap::new()).await,
            Then::Fails => self.answer(conn, Some(2), HashMap::new()).await,
            Then::Silence => self.answer(conn, None, HashMap::new()).await,
            Then::Closes => {
                let path = self.answer(conn, None, HashMap::new()).await;
                closes(conn).await;
                path
            }
        }
    }

    #[zbus(name = "OpenPipeWireRemote")]
    fn open_pipe_wire_remote(&self, session: OwnedObjectPath, _options: HashMap<String, OwnedValue>) -> zvariant::OwnedFd {
        assert_eq!(session, session_path());
        self.note("pipewire");
        let (mut here, there) = std::os::unix::net::UnixStream::pair().unwrap();
        here.write_all(b"pw").unwrap();
        OwnedFd::from(there).into()
    }
}

/// The desktop's own "stop sharing".
async fn closes(conn: &Connection) {
    let none: HashMap<&str, Value<'_>> = HashMap::new();
    conn.emit_signal(None::<&str>, session_path(), SESSION, "Closed", &(none,)).await.unwrap();
}

/// The portal's end of the line, and Conduit's.
async fn line(world: Option<&Shared>) -> (Connection, Connection) {
    let (a, b) = tokio::net::UnixStream::pair().unwrap();
    let mut server = zbus::connection::Builder::unix_stream(a).server(zbus::Guid::generate()).unwrap().p2p();
    if let Some(w) = world {
        server = server.serve_at(PATH, Portal(Arc::clone(w))).unwrap();
    }
    // Every test ends, also when nobody answers.
    let client = zbus::connection::Builder::unix_stream(b).p2p().method_timeout(Duration::from_secs(5));
    let (server, client) = tokio::try_join!(server.build(), client.build()).unwrap();
    // Calls to what is not there are answered, as a bus does.
    let _ = server.object_server();
    (server, client)
}

async fn start(world: World) -> (Shared, Connection, ScreenCast) {
    let world = Arc::new(Mutex::new(world));
    let (server, client) = line(Some(&world)).await;
    let cast = ScreenCast::on(client, Some("io.conduit.Conduit")).await.unwrap();
    (world, server, cast)
}

#[tokio::test]
async fn a_yes_brings_the_pictures_and_the_next_token() {
    let (world, _server, mut cast) = start(World::new(Then::Yes)).await;
    let got = cast.ask(Some("old")).await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(got.node, 42);
    assert_eq!(got.place, StreamPlace { position: Some((1000, 100)), size: Some((800, 400)), monitor: true });
    assert!(got.token.as_deref() == Some("next"), "each token is good for one use");
    let mut hello = [0u8; 2];
    std::fs::File::from(got.fd).read_exact(&mut hello).unwrap();
    assert_eq!(&hello, b"pw", "the descriptor arrived and works");
    {
        let w = world.lock().unwrap();
        let number = |k: &str| u32::try_from(&w.asked[k]).unwrap();
        assert_eq!((number("types"), number("persist_mode"), number("cursor_mode")), (1, 2, 2));
        assert_eq!(<&str>::try_from(&w.asked["restore_token"]).unwrap(), "old");
        assert!(!bool::try_from(&w.asked["multiple"]).unwrap());
    }
    cast.close().await;
    assert_eq!(did(&world), ["session", "sources", "question", "pipewire", "session closed"]);
}

#[tokio::test]
async fn a_no_is_a_no() {
    let (world, _server, mut cast) = start(World::new(Then::No)).await;
    assert!(matches!(cast.ask(None).await, Err(CastError::Declined)));
    assert!(!world.lock().unwrap().asked.contains_key("restore_token"));
    cast.close().await;
    assert_eq!(did(&world), ["session", "sources", "question", "session closed"], "asked once, and nothing is open");
}

#[tokio::test]
async fn a_request_that_fails_says_so() {
    let (_world, _server, mut cast) = start(World::new(Then::Fails)).await;
    assert!(matches!(cast.ask(None).await, Err(CastError::Refused(2))));
}

#[tokio::test]
async fn the_desktop_can_end_it_while_it_asks_and_later() {
    let (_world, _server, mut cast) = start(World::new(Then::Closes)).await;
    assert!(matches!(cast.ask(None).await, Err(CastError::Closed)));

    let (_world, server, mut cast) = start(World::new(Then::Yes)).await;
    assert!(cast.ask(None).await.is_ok());
    let waits = tokio::time::timeout(Duration::from_millis(50), cast.ended()).await;
    assert!(waits.is_err(), "it goes on until somebody ends it");
    closes(&server).await;
    tokio::time::timeout(Duration::from_secs(2), cast.ended()).await.expect("the end is noticed");
}

#[tokio::test]
async fn giving_up_takes_the_question_back() {
    let (world, _server, mut cast) = start(World::new(Then::Silence)).await;
    // The phone stopped looking.
    assert!(tokio::time::timeout(Duration::from_millis(100), cast.ask(None)).await.is_err());
    cast.close().await;
    assert_eq!(did(&world), ["session", "sources", "question", "question closed", "session closed"]);
}

#[tokio::test]
async fn a_task_that_just_ends_leaves_no_connection() {
    let (_world, server, mut cast) = start(World::new(Then::Yes)).await;
    let got = cast.ask(None).await;
    drop((cast, got));
    tokio::time::timeout(Duration::from_secs(2), server.closed()).await.expect("the portal sees it go");
}

#[tokio::test]
async fn an_older_portal_gets_no_token() {
    let (world, _server, mut cast) = start(World { version: 3, ..World::new(Then::Yes) }).await;
    assert!(cast.ask(Some("old")).await.is_ok());
    let w = world.lock().unwrap();
    assert!(!w.asked.contains_key("persist_mode") && !w.asked.contains_key("restore_token"));
}

#[tokio::test]
async fn without_a_portal_nothing_is_offered() {
    let (_server, client) = line(None).await;
    assert!(!offers(&client).await.unwrap_or(false));
    let mut cast = ScreenCast::on(client, None).await.unwrap();
    assert!(matches!(cast.ask(None).await, Err(CastError::Missing)));

    let windows_only = Arc::new(Mutex::new(World { types: 2, ..World::new(Then::Yes) }));
    let (_server, client) = line(Some(&windows_only)).await;
    assert!(!offers(&client).await.unwrap());
    windows_only.lock().unwrap().types = 3;
    let (_server, client) = line(Some(&windows_only)).await;
    assert!(offers(&client).await.unwrap());
}

// The two screens of the Mac's tests.
const MAIN: Monitor = Monitor { area: Area { x: 0, y: 0, width: 1000, height: 600 }, scale: 1.0 };
const SECOND: Monitor = Monitor { area: Area { x: 1000, y: 100, width: 800, height: 400 }, scale: 2.0 };

fn place(position: Option<(i32, i32)>, size: Option<(i32, i32)>) -> StreamPlace {
    StreamPlace { position, size, monitor: true }
}

#[test]
fn the_shared_monitor_is_found_or_nobody_guesses() {
    let two = [MAIN, SECOND];
    assert_eq!(shown_monitor(&place(Some((1000, 100)), Some((800, 400))), &two), Some(SECOND.area));
    assert_eq!(shown_monitor(&place(Some((0, 0)), Some((1600, 800))), &two), Some(SECOND.area), "size in pixels, no position");
    assert_eq!(shown_monitor(&place(None, Some((1000, 600))), &two), Some(MAIN.area));
    assert_eq!(shown_monitor(&place(Some((0, 0)), Some((640, 480))), &two), None, "a part of the screen");
    assert_eq!(shown_monitor(&place(None, None), &two), None);
    assert_eq!(shown_monitor(&place(None, None), &[MAIN]), Some(MAIN.area), "there is no other");
    let window = StreamPlace { monitor: false, ..place(Some((0, 0)), Some((1000, 600))) };
    assert_eq!(shown_monitor(&window, &[MAIN]), None);

    let twin = Monitor { area: Area { x: 1000, ..MAIN.area }, scale: 1.0 };
    let twins = [MAIN, twin];
    assert_eq!(shown_monitor(&place(Some((1000, 0)), Some((1000, 600))), &twins), Some(twin.area));
    assert_eq!(shown_monitor(&place(Some((0, 0)), Some((1000, 600))), &twins), None, "some portals say that for each");
}

#[test]
fn a_tap_lands_on_the_monitor_in_the_picture() {
    let two = [MAIN, SECOND];
    let at = |x, y, shown: &Monitor| {
        let (fx, fy) = on_desktop(x, y, &shown.area, &two);
        ((fx * 1800.0).round(), (fy * 600.0).round())
    };
    assert_eq!(at(0.0, 0.0, &SECOND), (1000.0, 100.0));
    assert_eq!(at(0.5, 0.5, &SECOND), (1400.0, 300.0));
    assert_eq!(at(1.0, 0.0, &MAIN), (999.0, 0.0), "the edge, not the next monitor");
    assert_eq!(on_desktop(0.25, 0.75, &MAIN.area, &[MAIN]), (0.25, 0.75), "one monitor is the whole desktop");
    // A monitor left of the first one.
    let left = Monitor { area: Area { x: -500, y: 0, width: 500, height: 600 }, scale: 1.0 };
    assert_eq!(on_desktop(0.0, 0.0, &MAIN.area, &[left, MAIN]).0, 500.0 / 1500.0);
}
