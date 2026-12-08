//! Class 2 WebDAV behavior over real loopback sockets against the in-memory mock phone.

use conduit_vfs::memory::MemoryVfs;
use conduit_vfs::{Depth, IfExists, VfsBackend};
use conduit_webdav::WebDavServer;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

const CHUNK: usize = 256 * 1024;

struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Resp {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn basic(user: &str, pass: &str) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let raw = format!("{user}:{pass}");
    let mut out = String::new();
    for c in raw.as_bytes().chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { A[((n >> (18 - 6 * i)) & 63) as usize] as char } else { '=' });
        }
    }
    format!("Basic {out}")
}

struct Client {
    s: BufReader<TcpStream>,
    /// `Authorization` value sent with every `req` (None = anonymous).
    auth: Option<String>,
}

impl Client {
    async fn connect(srv: &WebDavServer) -> Self {
        let mut c = Self::anonymous(srv.port()).await;
        c.auth = Some(basic(conduit_webdav::USERNAME, srv.auth_token()));
        c
    }

    async fn anonymous(port: u16) -> Self {
        Self { s: BufReader::new(TcpStream::connect(("127.0.0.1", port)).await.expect("connect")), auth: None }
    }

    fn auth_line(&self) -> String {
        self.auth.as_ref().map(|a| format!("Authorization: {a}\r\n")).unwrap_or_default()
    }

    async fn send(&mut self, raw: &[u8]) {
        self.s.get_mut().write_all(raw).await.expect("send");
    }

    async fn read(&mut self, head_only: bool) -> Resp {
        let mut line = String::new();
        self.s.read_line(&mut line).await.expect("status");
        let status: u16 = line.split(' ').nth(1).and_then(|s| s.parse().ok()).expect("status code");
        let mut headers = Vec::new();
        loop {
            let mut l = String::new();
            self.s.read_line(&mut l).await.expect("header");
            let l = l.trim_end();
            if l.is_empty() {
                break;
            }
            let (k, v) = l.split_once(':').expect("header colon");
            headers.push((k.to_owned(), v.trim().to_owned()));
        }
        let mut r = Resp { status, headers, body: Vec::new() };
        if status != 100 && !head_only {
            let len: usize = r.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
            let mut body = vec![0; len];
            self.s.read_exact(&mut body).await.expect("body");
            r.body = body;
        }
        r
    }

    async fn req(&mut self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Resp {
        let mut raw = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{}Content-Length: {}\r\n", self.auth_line(), body.len());
        for (k, v) in headers {
            raw.push_str(&format!("{k}: {v}\r\n"));
        }
        raw.push_str("\r\n");
        let mut bytes = raw.into_bytes();
        bytes.extend_from_slice(body);
        self.send(&bytes).await;
        self.read(method == "HEAD").await
    }
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 253) as u8).collect()
}

fn setup() -> (Arc<MemoryVfs>, WebDavServer) {
    let mem = Arc::new(MemoryVfs::new());
    mem.put_file("/DCIM/Camera/My Pic #1.jpg", &pattern(100)).expect("put");
    mem.put_file("/DCIM/Camera/big.mp4", &pattern(CHUNK * 2 + 10)).expect("put");
    mem.put_file("/Download/report.pdf", b"%PDF").expect("put");
    let server = WebDavServer::start(Arc::clone(&mem) as Arc<dyn VfsBackend>, &tokio::runtime::Handle::current()).expect("start");
    (mem, server)
}

#[tokio::test]
async fn options_advertises_class_2() {
    let (_m, srv) = setup();
    let mut c = Client::connect(&srv).await;
    let r = c.req("OPTIONS", "/", &[], b"").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("DAV"), Some("1, 2"));
    assert_eq!(r.header("MS-Author-Via"), Some("DAV"));
    assert!(r.header("Allow").is_some_and(|a| a.contains("LOCK") && a.contains("PROPFIND")));
}

#[tokio::test]
async fn propfind_depth_0_and_1() {
    let (_m, srv) = setup();
    let mut c = Client::connect(&srv).await;
    let r = c.req("PROPFIND", "/", &[("Depth", "0")], b"").await;
    assert_eq!(r.status, 207);
    let x = r.text();
    assert!(x.contains("<D:href>/</D:href>") && x.contains("<D:collection/>"), "{x}");
    assert!(x.contains("quota-available-bytes"), "{x}");
    assert_eq!(x.matches("<D:response>").count(), 1);

    let body = br#"<?xml version="1.0"?><D:propfind xmlns:D="DAV:"><D:allprop/></D:propfind>"#;
    let r = c.req("PROPFIND", "/DCIM/Camera/", &[("Depth", "1"), ("Content-Type", "application/xml")], body).await;
    assert_eq!(r.status, 207);
    let x = r.text();
    assert_eq!(x.matches("<D:response>").count(), 3, "{x}");
    assert!(x.contains("<D:href>/DCIM/Camera/</D:href>"));
    assert!(x.contains("<D:href>/DCIM/Camera/My%20Pic%20%231.jpg</D:href>"), "{x}");
    assert!(x.contains("<D:displayname>My Pic #1.jpg</D:displayname>"));
    assert!(x.contains("<D:getcontentlength>100</D:getcontentlength>"));
    assert!(x.contains("<D:getcontenttype>image/jpeg</D:getcontenttype>"));
    assert!(x.contains("<D:getlastmodified>") && x.contains("GMT</D:getlastmodified>"));

    assert_eq!(c.req("PROPFIND", "/DCIM", &[("Depth", "infinity")], b"").await.status, 403);
    assert_eq!(c.req("PROPFIND", "/missing", &[("Depth", "0")], b"").await.status, 404);
}

#[tokio::test]
async fn ranged_get_head_and_full_streaming() {
    let (_m, srv) = setup();
    let data = pattern(CHUNK * 2 + 10);
    let mut c = Client::connect(&srv).await;
    let r = c.req("GET", "/DCIM/Camera/big.mp4", &[("Range", "bytes=262140-262150")], b"").await;
    assert_eq!(r.status, 206);
    assert_eq!(r.header("Content-Range"), Some(format!("bytes 262140-262150/{}", data.len()).as_str()));
    assert_eq!(r.body, &data[262_140..=262_150], "range spanning a chunk boundary");
    assert_eq!(r.header("Accept-Ranges"), Some("bytes"));

    let r = c.req("GET", "/DCIM/Camera/big.mp4", &[("Range", "bytes=-5")], b"").await;
    assert_eq!((r.status, r.body.as_slice()), (206, &data[data.len() - 5..]));

    let r = c.req("GET", "/DCIM/Camera/big.mp4", &[], b"").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body, data, "multi-chunk streaming");

    let r = c.req("HEAD", "/DCIM/Camera/big.mp4", &[], b"").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("Content-Length"), Some(data.len().to_string().as_str()));
    assert!(r.header("ETag").is_some());

    let r = c.req("GET", "/DCIM/Camera/big.mp4", &[("Range", "bytes=999999999-")], b"").await;
    assert_eq!(r.status, 416);
    assert_eq!(r.header("Content-Range"), Some(format!("bytes */{}", data.len()).as_str()));
    // Connection still usable after all of the above.
    assert_eq!(c.req("GET", "/Download/report.pdf", &[], b"").await.body, b"%PDF");
}

#[tokio::test]
async fn chunked_put_with_100_continue() {
    let (mem, srv) = setup();
    let mut c = Client::connect(&srv).await;
    let head = format!("PUT /Download/new%20file.bin HTTP/1.1\r\nHost: localhost\r\n{}Transfer-Encoding: chunked\r\nExpect: 100-continue\r\n\r\n", c.auth_line());
    c.send(head.as_bytes()).await;
    assert_eq!(c.read(false).await.status, 100, "server must ask for the body");
    let payload = pattern(CHUNK + 1000);
    let mut body = Vec::new();
    for part in payload.chunks(70_000) {
        body.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
        body.extend_from_slice(part);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"0\r\n\r\n");
    c.send(&body).await;
    assert_eq!(c.read(false).await.status, 201);
    assert_eq!(mem.file("/Download/new file.bin").expect("on phone"), payload);
    assert_eq!(mem.open_writes(), 0);

    // Content-Length overwrite -> 204; missing parent -> 409; collection -> 405.
    assert_eq!(c.req("PUT", "/Download/new%20file.bin", &[], b"v2").await.status, 204);
    assert_eq!(mem.file("/Download/new file.bin").expect("v2"), b"v2");
    assert_eq!(c.req("PUT", "/Nope/x.txt", &[], b"x").await.status, 409);
    assert_eq!(c.req("PUT", "/Download", &[], b"x").await.status, 405);

    // Rejected before the body: the server must not wait for (or misparse) it.
    let mut c2 = Client::connect(&srv).await;
    let head = format!("PUT /Nope/y.txt HTTP/1.1\r\nHost: localhost\r\n{}Content-Length: 5\r\nExpect: 100-continue\r\n\r\n", c2.auth_line());
    c2.send(head.as_bytes()).await;
    let r = c2.read(false).await;
    assert_eq!(r.status, 409);
    assert_eq!(r.header("Connection"), Some("close"));
}

#[tokio::test]
async fn mkcol_move_copy_delete() {
    let (mem, srv) = setup();
    let mut c = Client::connect(&srv).await;
    assert_eq!(c.req("MKCOL", "/Projects", &[], b"").await.status, 201);
    assert_eq!(c.req("MKCOL", "/Projects", &[], b"").await.status, 405);
    assert_eq!(c.req("MKCOL", "/A/B", &[], b"").await.status, 409);
    assert_eq!(c.req("MKCOL", "/X", &[], b"<x/>").await.status, 415);

    let dest = |p: &str| format!("http://127.0.0.1:{}{p}", srv.port());
    let d = dest("/Projects/report.pdf");
    assert_eq!(c.req("MOVE", "/Download/report.pdf", &[("Destination", &d)], b"").await.status, 201);
    assert!(!mem.exists("/Download/report.pdf") && mem.file("/Projects/report.pdf").is_some());

    let d = dest("/Projects/copy.pdf");
    assert_eq!(c.req("COPY", "/Projects/report.pdf", &[("Destination", &d)], b"").await.status, 201);
    assert_eq!(mem.file("/Projects/copy.pdf").expect("copy"), b"%PDF");
    let d = dest("/Projects/copy.pdf");
    assert_eq!(c.req("COPY", "/Projects/report.pdf", &[("Destination", &d), ("Overwrite", "F")], b"").await.status, 412);
    assert_eq!(c.req("MOVE", "/Projects/report.pdf", &[("Destination", &d)], b"").await.status, 204, "overwrite");

    let d = dest("/Renamed");
    assert_eq!(c.req("MOVE", "/Projects", &[("Destination", &d)], b"").await.status, 201);
    assert!(mem.file("/Renamed/copy.pdf").is_some());
    let d = "http://evil.example/x";
    assert_eq!(c.req("MOVE", "/Renamed", &[("Destination", d)], b"").await.status, 502);

    assert_eq!(c.req("DELETE", "/Renamed", &[], b"").await.status, 204);
    assert!(!mem.exists("/Renamed/copy.pdf"));
    assert_eq!(c.req("DELETE", "/Renamed", &[], b"").await.status, 404);
}

#[tokio::test]
async fn protected_roots_and_traversal_are_403() {
    let (mem, srv) = setup();
    let mut c = Client::connect(&srv).await;
    for p in ["/", "/sdcard", "/sdcard/", "/storage", "/storage/emulated/0", "/storage/emulated/0/"] {
        assert_eq!(c.req("DELETE", p, &[], b"").await.status, 403, "{p}");
    }
    let d = format!("http://127.0.0.1:{}/x", srv.port());
    assert_eq!(c.req("MOVE", "/sdcard", &[("Destination", &d)], b"").await.status, 403);
    assert_eq!(c.req("GET", "/DCIM/%2e%2e/%2e%2e/etc/passwd", &[], b"").await.status, 403);
    assert_eq!(c.req("GET", "/DCIM/../etc", &[], b"").await.status, 403);
    assert!(mem.exists("/DCIM/Camera/big.mp4"));
}

#[tokio::test]
async fn lock_unlock_and_enforcement() {
    let (mem, srv) = setup();
    let mut c = Client::connect(&srv).await;
    let info = br#"<?xml version="1.0"?><D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype><D:owner><D:href>finder</D:href></D:owner></D:lockinfo>"#;
    let r = c.req("LOCK", "/Download/report.pdf", &[("Timeout", "Second-600"), ("Depth", "0")], info).await;
    assert_eq!(r.status, 200);
    let token = r.header("Lock-Token").expect("token").trim_matches(['<', '>']).to_owned();
    assert!(token.starts_with("opaquelocktoken:"));
    assert!(r.text().contains("<D:timeout>Second-600</D:timeout>") && r.text().contains("finder"));
    assert_eq!(c.req("LOCK", "/Download/report.pdf", &[], info).await.status, 423, "exclusive");

    assert_eq!(c.req("PUT", "/Download/report.pdf", &[], b"new").await.status, 423);
    let iff = format!("(<{token}>)");
    assert_eq!(c.req("PUT", "/Download/report.pdf", &[("If", &iff)], b"new").await.status, 204);
    assert_eq!(mem.file("/Download/report.pdf").expect("f"), b"new");

    let x = c.req("PROPFIND", "/Download/report.pdf", &[("Depth", "0")], b"").await.text();
    assert!(x.contains(&token), "lockdiscovery shows the lock");
    assert_eq!(c.req("LOCK", "/Download/report.pdf", &[("If", &iff), ("Timeout", "Second-30")], b"").await.status, 200, "refresh");

    let lt = format!("<{token}>");
    assert_eq!(c.req("UNLOCK", "/Download/report.pdf", &[("Lock-Token", &lt)], b"").await.status, 204);
    assert_eq!(c.req("UNLOCK", "/Download/report.pdf", &[("Lock-Token", &lt)], b"").await.status, 409);
    assert_eq!(c.req("PUT", "/Download/report.pdf", &[], b"free").await.status, 204);

    // Locking an unmapped URL creates an empty resource.
    let r = c.req("LOCK", "/Download/fresh.txt", &[], info).await;
    assert_eq!(r.status, 201);
    assert_eq!(mem.file("/Download/fresh.txt").expect("created"), b"");
}

#[tokio::test]
async fn finder_metadata_never_reaches_the_phone() {
    let (mem, srv) = setup();
    let mut c = Client::connect(&srv).await;
    assert_eq!(c.req("PUT", "/DCIM/.DS_Store", &[], b"bud1").await.status, 201);
    assert_eq!(c.req("PUT", "/DCIM/Camera/._My%20Pic%20%231.jpg", &[], b"appledouble").await.status, 201);
    assert_eq!(c.req("MKCOL", "/.Trashes", &[], b"").await.status, 201);
    assert_eq!(c.req("MKCOL", "/.Spotlight-V100", &[], b"").await.status, 201);
    assert_eq!(c.req("PUT", "/.Spotlight-V100/Store-V2", &[], b"x").await.status, 201);
    assert_eq!(c.req("GET", "/DCIM/.DS_Store", &[], b"").await.body, b"bud1");

    let x = c.req("PROPFIND", "/DCIM", &[("Depth", "1")], b"").await.text();
    assert!(x.contains("/DCIM/.DS_Store"), "listed from memory: {x}");

    let d = format!("http://127.0.0.1:{}/DCIM/._renamed", srv.port());
    assert_eq!(c.req("MOVE", "/DCIM/Camera/._My%20Pic%20%231.jpg", &[("Destination", &d)], b"").await.status, 201);
    assert_eq!(c.req("DELETE", "/DCIM/.DS_Store", &[], b"").await.status, 204);
    assert_eq!(c.req("GET", "/DCIM/.DS_Store", &[], b"").await.status, 404);

    let touched = mem.touched_paths();
    assert!(touched.iter().all(|p| !conduit_vfs::is_macos_metadata_path(p)), "{touched:?}");
    assert!(!mem.exists("/DCIM/.DS_Store") && !mem.exists("/.Trashes") && !mem.exists("/.Spotlight-V100"));
}

#[tokio::test]
async fn metadata_store_is_capped() {
    let mem = Arc::new(MemoryVfs::new());
    let srv = WebDavServer::start_with_meta_cap(mem.clone(), &tokio::runtime::Handle::current(), 1024).expect("start");
    let mut c = Client::connect(&srv).await;
    assert_eq!(c.req("PUT", "/.DS_Store", &[], &[0; 2048]).await.status, 507);
    assert_eq!(c.req("PUT", "/.DS_Store", &[], &[0; 512]).await.status, 201);
}

#[tokio::test]
async fn rejects_browser_and_rebinding_requests() {
    let (_m, srv) = setup();
    let mut c = Client::connect(&srv).await;
    c.send(b"GET /Download/report.pdf HTTP/1.1\r\nHost: attacker.example\r\n\r\n").await;
    assert_eq!(c.read(false).await.status, 400);
    let mut c = Client::connect(&srv).await;
    let head = format!("GET /Download/report.pdf HTTP/1.1\r\nHost: 127.0.0.1\r\n{}Origin: http://attacker.example\r\n\r\n", c.auth_line());
    c.send(head.as_bytes()).await;
    assert_eq!(c.read(false).await.status, 403);
    let mut c = Client::connect(&srv).await;
    c.send(b"GARBAGE\r\n\r\n").await;
    assert_eq!(c.read(false).await.status, 400);
}

#[tokio::test]
async fn stop_closes_the_port() {
    let (_m, srv) = setup();
    let port = srv.port();
    srv.stop();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

#[tokio::test]
async fn every_method_requires_basic_auth() {
    let (mem, srv) = setup();
    let mut anon = Client::anonymous(srv.port()).await;
    for (m, p) in [("OPTIONS", "/"), ("PROPFIND", "/"), ("GET", "/Download/report.pdf"), ("HEAD", "/Download/report.pdf"),
                   ("PUT", "/Download/x.txt"), ("MKCOL", "/X"), ("DELETE", "/Download/report.pdf"), ("LOCK", "/Download/report.pdf"),
                   ("UNLOCK", "/Download/report.pdf"), ("MOVE", "/Download/report.pdf"), ("COPY", "/Download/report.pdf")] {
        let r = anon.req(m, p, &[("Depth", "0")], b"").await;
        assert_eq!(r.status, 401, "{m}");
        assert_eq!(r.header("WWW-Authenticate"), Some("Basic realm=\"Conduit\", charset=\"UTF-8\""), "{m}");
    }
    assert!(mem.exists("/Download/report.pdf") && !mem.exists("/X") && !mem.exists("/Download/x.txt"));

    let mut wrong = Client::anonymous(srv.port()).await;
    for auth in [basic("conduit", "nope"), basic("admin", srv.auth_token()), format!("Bearer {}", srv.auth_token()), "Basic %%%".into()] {
        wrong.auth = Some(auth);
        assert_eq!(wrong.req("PROPFIND", "/", &[("Depth", "0")], b"").await.status, 401);
    }

    let mut ok = Client::connect(&srv).await;
    assert_eq!(ok.req("OPTIONS", "/", &[], b"").await.status, 200);
    assert_eq!(ok.req("PROPFIND", "/", &[("Depth", "0")], b"").await.status, 207);
    assert_eq!(ok.req("GET", "/Download/report.pdf", &[], b"").await.status, 200);
}

#[tokio::test]
async fn tokens_are_fresh_per_server_and_not_reusable() {
    let (_m, a) = setup();
    let (_m2, b) = setup();
    assert_eq!(a.auth_token().len(), 64);
    assert_ne!(a.auth_token(), b.auth_token());
    let mut cross = Client::anonymous(b.port()).await;
    cross.auth = Some(basic(conduit_webdav::USERNAME, a.auth_token()));
    assert_eq!(cross.req("PROPFIND", "/", &[("Depth", "0")], b"").await.status, 401);
}

const WEBDAVFS_QUOTA_BODY: &[u8] = b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:propfind xmlns:D=\"DAV:\">\n<D:prop>\n<D:quota-available-bytes/>\n<D:quota-used-bytes/>\n<D:quota/>\n<D:quotaused/>\n</D:prop>\n</D:propfind>\n";
const WEBDAVFS_UA: &str = "WebDAVFS/3.0.0 (03008000) Darwin/27.2.0 (arm64)";

/// The statfs request macOS webdavfs_agent sends (captured on macOS 27), from a generic client:
/// full RFC 4331 + legacy quota.
#[tokio::test]
async fn quota_request_gets_rfc4331_and_legacy_quota() {
    let (mem, srv) = setup();
    let summary = mem.storage_summary().await.expect("summary");
    let mut c = Client::connect(&srv).await;
    let body = WEBDAVFS_QUOTA_BODY;
    let r = c.req("PROPFIND", "/", &[("Depth", "0"), ("Content-Type", "text/xml")], body).await;
    assert_eq!(r.status, 207);
    let x = r.text();
    assert!(x.contains("<D:multistatus xmlns:D=\"DAV:\">"), "{x}");
    assert!(x.contains("<D:href>/</D:href>"), "{x}");
    assert!(x.contains(&format!("<D:quota-available-bytes>{}</D:quota-available-bytes>", summary.free_bytes)), "{x}");
    assert!(x.contains(&format!("<D:quota-used-bytes>{}</D:quota-used-bytes>", summary.used_bytes)), "{x}");
    assert!(x.contains(&format!("<D:quota>{}</D:quota>", summary.total_bytes / 512)), "{x}");
    assert!(x.contains(&format!("<D:quotaused>{}</D:quotaused>", summary.used_bytes / 512)), "{x}");
    assert_eq!(x.matches("<D:propstat>").count(), 1, "all four found, no 404 propstat: {x}");
    assert!(x.contains("<D:status>HTTP/1.1 200 OK</D:status>"));
    assert!(!x.contains("displayname"), "only requested properties: {x}");
    // Non-root collections carry no quota (and say so per property).
    let r = c.req("PROPFIND", "/DCIM", &[("Depth", "0")], body).await;
    assert!(r.text().contains("404 Not Found"));
}

/// Served under `/<volume name>/` (how the app mounts, so Finder shows the device name).
#[tokio::test]
async fn named_mount_prefixes_paths_and_hrefs() {
    let mem = Arc::new(MemoryVfs::new());
    mem.put_file("/DCIM/a b.jpg", b"x").expect("put");
    let srv = WebDavServer::start_named(mem.clone(), &tokio::runtime::Handle::current(), "Pixel 8/Pro").expect("start");
    assert_eq!(srv.volume_name(), "Pixel 8_Pro");
    assert_eq!(srv.mount_path(), "/Pixel%208_Pro/");
    let mut c = Client::connect(&srv).await;
    let r = c.req("PROPFIND", "/Pixel%208_Pro/", &[("Depth", "1")], b"").await;
    assert_eq!(r.status, 207);
    let x = r.text();
    assert!(x.contains("<D:href>/Pixel%208_Pro/</D:href>") && x.contains("<D:href>/Pixel%208_Pro/DCIM/</D:href>"), "{x}");
    assert!(x.contains("quota-available-bytes"), "prefix root is the volume root: {x}");
    assert_eq!(c.req("GET", "/Pixel%208_Pro/DCIM/a%20b.jpg", &[], b"").await.body, b"x");
    assert_eq!(c.req("GET", "/DCIM/a%20b.jpg", &[], b"").await.status, 404, "outside the prefix");
    let d = format!("http://localhost:{}/Pixel%208_Pro/DCIM/c.jpg", srv.port());
    assert_eq!(c.req("MOVE", "/Pixel%208_Pro/DCIM/a%20b.jpg", &[("Destination", &d)], b"").await.status, 201);
    assert!(mem.exists("/DCIM/c.jpg"));
    assert_eq!(c.req("DELETE", "/Pixel%208_Pro/", &[], b"").await.status, 403);
    assert_eq!(c.req("DELETE", "/Pixel%208_Pro/sdcard", &[], b"").await.status, 403);
}

/// Regression test for the ~90 s mount stall: macOS's kernel client must never be given a volume
/// size, or `mount(2)` deadlocks on its own statfs until the kext's 9 x 10 s receive timeout.
/// The phone is still asked nothing for these requests, and other properties are unaffected.
#[tokio::test]
async fn macos_webdavfs_never_receives_quota() {
    let (_mem, srv) = setup();
    let mut c = Client::connect(&srv).await;
    let ua = [("Depth", "0"), ("Content-Type", "text/xml"), ("User-Agent", WEBDAVFS_UA)];
    let r = c.req("PROPFIND", "/", &ua, WEBDAVFS_QUOTA_BODY).await;
    assert_eq!(r.status, 207);
    let x = r.text();
    assert!(!x.contains("<D:quota-available-bytes>") && !x.contains("<D:quota>"), "no values: {x}");
    assert!(x.contains("<D:quota-available-bytes/><D:quota-used-bytes/><D:quota/><D:quotaused/></D:prop><D:status>HTTP/1.1 404 Not Found"), "{x}");
    assert!(!x.contains("200 OK"), "nothing found at all, so the kext sees f_blocks == 0: {x}");

    // allprop from webdavfs: everything except quota.
    let r = c.req("PROPFIND", "/", &[("Depth", "0"), ("User-Agent", WEBDAVFS_UA)], b"").await;
    let x = r.text();
    assert!(x.contains("<D:resourcetype><D:collection/></D:resourcetype>") && !x.contains("quota"), "{x}");

    // The same request without the webdavfs User-Agent still gets real quota.
    let r = c.req("PROPFIND", "/", &[("Depth", "0")], WEBDAVFS_QUOTA_BODY).await;
    assert!(r.text().contains("<D:quota-available-bytes>"));
}

// ---- MOVE / COPY safety (audit F-11, F-12, F-13) ----------------------------------------------

use conduit_protocol::vfs::{ListPage, MediaPage, ReadChunk, Thumbnail};
use conduit_protocol::{FileEntry, MediaCategory, StorageSummary};
use conduit_vfs::{VfsError, VfsFuture};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Memory phone that counts staged-write and rename calls made without the tunnel's busy guard,
/// and can fail a rename or a commit the way a dropped tunnel would.
struct Faulty {
    inner: Arc<MemoryVfs>,
    handle: conduit_transport::TransportHandle,
    unguarded: AtomicUsize,
    fail_rename: AtomicBool,
    fail_commit: AtomicBool,
}

impl Faulty {
    fn new(inner: Arc<MemoryVfs>) -> Arc<Self> {
        let handle = conduit_transport::TransportHandle::spawn(
            conduit_transport::TransportConfig::new(1, vec![7; 32]),
            Arc::new(conduit_transport::NoopHooks),
        );
        Arc::new(Self {
            inner,
            handle,
            unguarded: AtomicUsize::new(0),
            fail_rename: AtomicBool::new(false),
            fail_commit: AtomicBool::new(false),
        })
    }

    fn check(&self) {
        if self.handle.busy_count() == 0 {
            self.unguarded.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl VfsBackend for Faulty {
    fn list<'a>(&'a self, p: &'a str, o: u32, l: u32) -> VfsFuture<'a, ListPage> { self.inner.list(p, o, l) }
    fn stat<'a>(&'a self, p: &'a str) -> VfsFuture<'a, FileEntry> { self.inner.stat(p) }
    fn read<'a>(&'a self, p: &'a str, o: u64, l: u32) -> VfsFuture<'a, ReadChunk> {
        self.check();
        self.inner.read(p, o, l)
    }
    fn write_open<'a>(&'a self, p: &'a str, e: u64, o: IfExists) -> VfsFuture<'a, u32> {
        self.check();
        self.inner.write_open(p, e, o)
    }
    fn write_chunk<'a>(&'a self, id: u32, o: u64, d: &'a [u8]) -> VfsFuture<'a, ()> {
        self.check();
        self.inner.write_chunk(id, o, d)
    }
    fn write_commit(&self, id: u32) -> VfsFuture<'_, FileEntry> {
        self.check();
        if self.fail_commit.load(Ordering::SeqCst) {
            // The phone dropped the staged file (session replaced); nothing was committed.
            let inner = Arc::clone(&self.inner);
            return Box::pin(async move {
                let _ = inner.write_abort(id).await;
                Err(VfsError::Unavailable)
            });
        }
        self.inner.write_commit(id)
    }
    fn write_abort(&self, id: u32) -> VfsFuture<'_, ()> { self.inner.write_abort(id) }
    fn mkdir<'a>(&'a self, p: &'a str) -> VfsFuture<'a, ()> { self.inner.mkdir(p) }
    fn rename<'a>(&'a self, f: &'a str, t: &'a str, o: IfExists) -> VfsFuture<'a, ()> {
        self.check();
        if self.fail_rename.load(Ordering::SeqCst) {
            return Box::pin(async { Err(VfsError::Unavailable) });
        }
        self.inner.rename(f, t, o)
    }
    fn delete<'a>(&'a self, p: &'a str, r: Depth) -> VfsFuture<'a, ()> { self.inner.delete(p, r) }
    fn storage_summary(&self) -> VfsFuture<'_, StorageSummary> { self.inner.storage_summary() }
    fn media_query<'a>(&'a self, c: MediaCategory, q: &'a str, o: u32, l: u32) -> VfsFuture<'a, MediaPage> {
        self.inner.media_query(c, q, o, l)
    }
    fn media_thumb<'a>(&'a self, p: &'a str, m: u16) -> VfsFuture<'a, Thumbnail> { self.inner.media_thumb(p, m) }
    fn search<'a>(&'a self, r: &'a str, q: &'a str, l: u32) -> VfsFuture<'a, ListPage> { self.inner.search(r, q, l) }
    fn busy_guard(&self) -> Option<conduit_transport::BusyGuard> { Some(self.handle.busy_guard()) }
}

fn faulty_setup() -> (Arc<MemoryVfs>, Arc<Faulty>, WebDavServer) {
    let mem = Arc::new(MemoryVfs::new());
    mem.put_file("/Docs/new.txt", b"new").expect("put");
    mem.put_file("/Docs/old.txt", b"old").expect("put");
    mem.put_file("/Docs/big.bin", &pattern(CHUNK * 2 + 10)).expect("put");
    let f = Faulty::new(Arc::clone(&mem));
    let srv = WebDavServer::start(Arc::clone(&f) as Arc<dyn VfsBackend>, &tokio::runtime::Handle::current()).expect("start");
    (mem, f, srv)
}

/// F-11: a failed rename over an existing file must leave the destination intact.
#[tokio::test]
async fn move_overwrite_never_deletes_the_destination_before_the_rename() {
    let (mem, f, srv) = faulty_setup();
    let mut c = Client::connect(&srv).await;
    let d = format!("http://127.0.0.1:{}/Docs/old.txt", srv.port());
    f.fail_rename.store(true, Ordering::SeqCst);
    let r = c.req("MOVE", "/Docs/new.txt", &[("Destination", &d)], b"").await;
    assert!(r.status >= 400, "failed rename reports an error, got {}", r.status);
    assert_eq!(mem.file("/Docs/old.txt").expect("destination survives"), b"old");
    assert_eq!(mem.file("/Docs/new.txt").expect("source survives"), b"new");

    f.fail_rename.store(false, Ordering::SeqCst);
    assert_eq!(c.req("MOVE", "/Docs/new.txt", &[("Destination", &d)], b"").await.status, 204);
    assert_eq!(mem.file("/Docs/old.txt").expect("replaced"), b"new");
    assert!(!mem.exists("/Docs/new.txt"));
}

/// F-11: a failed staged commit (COPY and Finder's safe-save MOVE from `.TemporaryItems`) leaves
/// the destination as it was, and the safe-save bytes stay in memory for a retry.
#[tokio::test]
async fn copy_and_safe_save_overwrite_keep_the_destination_on_failure() {
    let (mem, f, srv) = faulty_setup();
    let mut c = Client::connect(&srv).await;
    let d = format!("http://127.0.0.1:{}/Docs/old.txt", srv.port());
    f.fail_commit.store(true, Ordering::SeqCst);
    let r = c.req("COPY", "/Docs/new.txt", &[("Destination", &d)], b"").await;
    assert!(r.status >= 400, "failed copy reports an error, got {}", r.status);
    assert_eq!(mem.file("/Docs/old.txt").expect("destination survives copy"), b"old");

    assert_eq!(c.req("PUT", "/.TemporaryItems/save.txt", &[], b"saved").await.status, 201);
    let r = c.req("MOVE", "/.TemporaryItems/save.txt", &[("Destination", &d)], b"").await;
    assert!(r.status >= 400, "failed safe-save reports an error, got {}", r.status);
    assert_eq!(mem.file("/Docs/old.txt").expect("destination survives safe-save"), b"old");
    assert_eq!(c.req("GET", "/.TemporaryItems/save.txt", &[], b"").await.body, b"saved");

    f.fail_commit.store(false, Ordering::SeqCst);
    assert_eq!(c.req("MOVE", "/.TemporaryItems/save.txt", &[("Destination", &d)], b"").await.status, 204);
    assert_eq!(mem.file("/Docs/old.txt").expect("saved"), b"saved");
    assert_eq!(c.req("COPY", "/Docs/new.txt", &[("Destination", &d)], b"").await.status, 204);
    assert_eq!(mem.file("/Docs/old.txt").expect("copied"), b"new");
    // A directory destination is still replaced as a whole.
    mem.put_file("/Dir/inner.txt", b"x").expect("put");
    let dd = format!("http://127.0.0.1:{}/Dir", srv.port());
    assert_eq!(c.req("COPY", "/Docs/new.txt", &[("Destination", &dd)], b"").await.status, 204);
    assert_eq!(mem.file("/Dir").expect("file replaced the directory"), b"new");
}

/// F-12: MOVE / COPY onto an ancestor of the source is refused before anything is deleted.
#[tokio::test]
async fn move_or_copy_onto_an_ancestor_is_403() {
    let (mem, _f, srv) = faulty_setup();
    mem.put_file("/Docs/sub/deep.txt", b"deep").expect("put");
    let mut c = Client::connect(&srv).await;
    for (src, dest) in [("/Docs/new.txt", "/Docs"), ("/Docs/sub/deep.txt", "/Docs"), ("/Docs/sub", "/Docs")] {
        let d = format!("http://127.0.0.1:{}{dest}", srv.port());
        for m in ["MOVE", "COPY"] {
            assert_eq!(c.req(m, src, &[("Destination", &d)], b"").await.status, 403, "{m} {src} -> {dest}");
        }
    }
    assert_eq!(mem.file("/Docs/new.txt").expect("kept"), b"new");
    assert_eq!(mem.file("/Docs/sub/deep.txt").expect("kept"), b"deep");
    assert_eq!(mem.file("/Docs/old.txt").expect("kept"), b"old");
}

/// F-13: COPY, MOVE from the metadata store and LOCK-create hold the busy guard on every call.
#[tokio::test]
async fn staged_writes_outside_put_hold_the_busy_guard() {
    let (mem, f, srv) = faulty_setup();
    let mut c = Client::connect(&srv).await;
    let port = srv.port();
    let d = format!("http://127.0.0.1:{port}/Docs/big-copy.bin");
    assert_eq!(c.req("COPY", "/Docs/big.bin", &[("Destination", &d)], b"").await.status, 201);
    assert_eq!(mem.file("/Docs/big-copy.bin").expect("copied"), pattern(CHUNK * 2 + 10));

    assert_eq!(c.req("PUT", "/.TemporaryItems/doc.txt", &[], &pattern(CHUNK + 3)).await.status, 201);
    let d = format!("http://127.0.0.1:{port}/Docs/doc.txt");
    assert_eq!(c.req("MOVE", "/.TemporaryItems/doc.txt", &[("Destination", &d)], b"").await.status, 201);
    let d = format!("http://127.0.0.1:{port}/Docs/renamed.txt");
    assert_eq!(c.req("MOVE", "/Docs/doc.txt", &[("Destination", &d)], b"").await.status, 201);

    let info = br#"<?xml version="1.0"?><D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>"#;
    assert_eq!(c.req("LOCK", "/Docs/locked.txt", &[], info).await.status, 201);
    assert!(mem.exists("/Docs/locked.txt"));

    assert_eq!(f.unguarded.load(Ordering::SeqCst), 0, "every phone write ran under the busy guard");
    assert_eq!(f.handle.busy_count(), 0, "released after each request");
}

/// Memory phone with response latency: handles each read / staged chunk in arrival order (like
/// the companion's single RPC worker), answers after a short delay, records arrival offsets and
/// the peak number of requests in flight, and can fail the chunk at one offset.
struct Slow {
    inner: Arc<MemoryVfs>,
    arrivals: std::sync::Mutex<Vec<u64>>,
    live: AtomicUsize,
    peak: AtomicUsize,
    fail_write_at: std::sync::Mutex<Option<u64>>,
}

impl Slow {
    fn new(inner: Arc<MemoryVfs>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            arrivals: Default::default(),
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            fail_write_at: Default::default(),
        })
    }

    fn track<'a, T: Send + 'a>(&'a self, offset: u64, fail: bool, f: VfsFuture<'a, T>) -> VfsFuture<'a, T> {
        self.arrivals.lock().expect("arrivals").push(offset);
        let now = self.live.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        Box::pin(async move {
            let r = if fail { Err(VfsError::Unavailable) } else { f.await };
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            self.live.fetch_sub(1, Ordering::SeqCst);
            r
        })
    }

    fn take(&self) -> (Vec<u64>, usize) {
        let a = std::mem::take(&mut *self.arrivals.lock().expect("arrivals"));
        (a, self.peak.swap(0, Ordering::SeqCst))
    }
}

impl VfsBackend for Slow {
    fn list<'a>(&'a self, p: &'a str, o: u32, l: u32) -> VfsFuture<'a, ListPage> { self.inner.list(p, o, l) }
    fn stat<'a>(&'a self, p: &'a str) -> VfsFuture<'a, FileEntry> { self.inner.stat(p) }
    fn read<'a>(&'a self, p: &'a str, o: u64, l: u32) -> VfsFuture<'a, ReadChunk> { self.track(o, false, self.inner.read(p, o, l)) }
    fn write_open<'a>(&'a self, p: &'a str, e: u64, o: IfExists) -> VfsFuture<'a, u32> { self.inner.write_open(p, e, o) }
    fn write_chunk<'a>(&'a self, id: u32, o: u64, d: &'a [u8]) -> VfsFuture<'a, ()> {
        let fail = *self.fail_write_at.lock().expect("fail") == Some(o);
        self.track(o, fail, self.inner.write_chunk(id, o, d))
    }
    fn write_commit(&self, id: u32) -> VfsFuture<'_, FileEntry> { self.inner.write_commit(id) }
    fn write_abort(&self, id: u32) -> VfsFuture<'_, ()> { self.inner.write_abort(id) }
    fn mkdir<'a>(&'a self, p: &'a str) -> VfsFuture<'a, ()> { self.inner.mkdir(p) }
    fn rename<'a>(&'a self, f: &'a str, t: &'a str, o: IfExists) -> VfsFuture<'a, ()> { self.inner.rename(f, t, o) }
    fn delete<'a>(&'a self, p: &'a str, r: Depth) -> VfsFuture<'a, ()> { self.inner.delete(p, r) }
    fn storage_summary(&self) -> VfsFuture<'_, StorageSummary> { self.inner.storage_summary() }
    fn media_query<'a>(&'a self, c: MediaCategory, q: &'a str, o: u32, l: u32) -> VfsFuture<'a, MediaPage> {
        self.inner.media_query(c, q, o, l)
    }
    fn media_thumb<'a>(&'a self, p: &'a str, m: u16) -> VfsFuture<'a, Thumbnail> { self.inner.media_thumb(p, m) }
    fn search<'a>(&'a self, r: &'a str, q: &'a str, l: u32) -> VfsFuture<'a, ListPage> { self.inner.search(r, q, l) }
}

/// Task 9: PUT keeps 2 staged chunks in flight and GET prefetches 4 reads; both byte-identical,
/// in offset order; a failed chunk aborts the staged write.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn put_and_get_are_pipelined_in_order() {
    let mem = Arc::new(MemoryVfs::new());
    mem.put_file("/Docs/.keep", b"").expect("put");
    let slow = Slow::new(Arc::clone(&mem));
    let srv = WebDavServer::start(Arc::clone(&slow) as Arc<dyn VfsBackend>, &tokio::runtime::Handle::current()).expect("start");
    let mut c = Client::connect(&srv).await;
    let data = pattern(CHUNK * 7 + 33);
    let offsets: Vec<u64> = (0..data.len()).step_by(CHUNK).map(|o| o as u64).collect();

    assert_eq!(c.req("PUT", "/Docs/big.bin", &[], &data).await.status, 201);
    assert!(mem.file("/Docs/big.bin").expect("stored") == data, "PUT byte-identical");
    assert_eq!(mem.open_writes(), 0);
    let (arrivals, peak) = slow.take();
    assert_eq!(arrivals, offsets, "chunks reach the phone in offset order");
    assert_eq!(peak, 2, "two chunks in flight");

    let r = c.req("GET", "/Docs/big.bin", &[], b"").await;
    assert_eq!(r.status, 200);
    assert!(r.body == data, "GET byte-identical");
    let (arrivals, peak) = slow.take();
    assert_eq!(arrivals, offsets);
    assert_eq!(peak, 4, "four reads prefetched");

    let r = c.req("GET", "/Docs/big.bin", &[("Range", &format!("bytes={}-{}", CHUNK + 5, CHUNK * 3 + 7))], b"").await;
    assert_eq!(r.status, 206);
    assert!(r.body[..] == data[CHUNK + 5..=CHUNK * 3 + 7], "range byte-identical");
    slow.take();

    *slow.fail_write_at.lock().expect("fail") = Some(3 * CHUNK as u64);
    let r = c.req("PUT", "/Docs/broken.bin", &[], &data).await;
    assert_eq!(r.status, 503, "failed chunk reported");
    assert!(!mem.exists("/Docs/broken.bin"), "nothing committed");
    assert_eq!(mem.open_writes(), 0, "staged write aborted");
    let (arrivals, _) = slow.take();
    assert!(arrivals.len() <= 5, "stops sending after the failure: {arrivals:?}");
}

/// R-21: a large directory is streamed with an exact Content-Length.
#[tokio::test]
async fn propfind_streams_large_directories() {
    let mem = Arc::new(MemoryVfs::new());
    for i in 0..3000 {
        mem.put_file(&format!("/Big/file-{i:05}.txt"), b"x").expect("put");
    }
    let srv = WebDavServer::start(Arc::clone(&mem) as Arc<dyn VfsBackend>, &tokio::runtime::Handle::current()).expect("start");
    let mut c = Client::connect(&srv).await;
    let r = c.req("PROPFIND", "/Big", &[("Depth", "1")], b"").await;
    assert_eq!(r.status, 207);
    let text = r.text();
    assert!(r.body.len() > 64 * 1024, "spans several flushes");
    assert_eq!(text.matches("<D:response>").count(), 3001);
    assert!(text.starts_with("<?xml") && text.ends_with("</D:multistatus>"));
    assert!(text.contains("/Big/file-02999.txt"));
    // The connection is still in sync for the next request.
    assert_eq!(c.req("PROPFIND", "/Big/file-00000.txt", &[("Depth", "0")], b"").await.status, 207);
}
