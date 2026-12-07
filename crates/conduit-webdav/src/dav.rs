//! WebDAV Class 2 method handlers (RFC 4918) over a [`VfsBackend`].

use crate::auth::{Credentials, REALM_HEADER};
use crate::encode::{encode_href, http_date, iso8601, percent_decode, xml_escape};
use crate::http::{write_head, Body, Request};
use crate::junk::MetaStore;
use crate::locks::{covers, tokens_in, Lock, LockError, LockTable, MAX_TIMEOUT};
use conduit_protocol::vfs::{ReadChunk, MAX_CHUNK};
use conduit_protocol::{FileEntry, StorageSummary};
use conduit_vfs::path::{is_protected, is_within, join, normalize};
use conduit_vfs::{is_macos_metadata_name, is_macos_metadata_path, AbortWriteOnDrop, VfsBackend, VfsError, Window};
use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncWrite, AsyncWriteExt};

const MAX_XML_BODY: usize = 64 * 1024;
/// Bodies we are willing to read and drop to keep a connection alive after an early error.
const MAX_DISCARD: u64 = 1024 * 1024;
const MAX_COPY_ENTRIES: usize = 10_000;
/// A PROPFIND response is written to the socket whenever this much XML is buffered.
const PROPFIND_FLUSH: usize = 64 * 1024;
const MULTISTATUS_OPEN: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">";
const MULTISTATUS_CLOSE: &str = "</D:multistatus>";
const XML_CONTENT_TYPE: &str = "application/xml; charset=\"utf-8\"";
/// WebDAV GET: `vfs.read`s prefetched while earlier chunks are written to the socket.
const GET_PREFETCH: usize = 4;
/// WebDAV PUT: `vfs.write_chunk`s in flight.
const PUT_WINDOW: usize = 2;
const ALLOW: &str = "OPTIONS, PROPFIND, GET, HEAD, PUT, DELETE, MKCOL, MOVE, COPY, LOCK, UNLOCK";

pub(crate) struct Ctx {
    pub vfs: Arc<dyn VfsBackend>,
    pub creds: Credentials,
    /// Decoded URL prefix the phone root is served under (`/Pixel 8 Pro`), or empty for `/`.
    /// webdavfs names the volume after the last URL path component, so this becomes the
    /// volume name Finder shows.
    pub prefix: String,
    pub meta: MetaStore,
    pub locks: LockTable,
}

pub(crate) enum Reply {
    Simple { status: u16, headers: Vec<(&'static str, String)>, body: Vec<u8>, omit_body: bool },
    /// Response already written; `keep` says whether the connection is still usable.
    Streamed { keep: bool },
}

fn simple(status: u16) -> Reply {
    Reply::Simple { status, headers: Vec::new(), body: Vec::new(), omit_body: false }
}

fn with(status: u16, headers: Vec<(&'static str, String)>, body: Vec<u8>) -> Reply {
    Reply::Simple { status, headers, body, omit_body: false }
}

fn xml(status: u16, body: String, mut headers: Vec<(&'static str, String)>) -> Reply {
    headers.push(("Content-Type", XML_CONTENT_TYPE.into()));
    with(status, headers, body.into_bytes())
}

pub(crate) fn status_of(e: &VfsError) -> u16 {
    match e {
        VfsError::NotFound => 404,
        VfsError::Forbidden | VfsError::OutsideJail | VfsError::ProtectedRoot => 403,
        VfsError::InvalidPath => 400,
        VfsError::Conflict => 409,
        VfsError::RangeNotSatisfiable => 416,
        VfsError::InsufficientStorage | VfsError::TooLarge => 507,
        VfsError::Unavailable => 503,
        VfsError::Timeout => 504,
        VfsError::Remote(_) | VfsError::Protocol(_) | VfsError::Io(_) => 502,
    }
}

/// A request target resolved to a jailed virtual path; `raw` keeps the decoded spelling so the
/// protected-root check sees `/sdcard` and `/storage` as typed.
struct Target {
    raw: String,
    path: String,
}

fn resolve(target: &str, prefix: &str) -> Result<Target, u16> {
    let t = match target.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") => {
            match rest.find('/') {
                Some(i) => &rest[i..],
                None => "/",
            }
        }
        Some(_) => return Err(400),
        None => target,
    };
    let t = t.split(['?', '#']).next().unwrap_or("/");
    let decoded = percent_decode(t).ok_or(400u16)?;
    let raw = if prefix.is_empty() {
        decoded
    } else {
        match decoded.strip_prefix(prefix) {
            Some("") => "/".to_owned(),
            Some(rest) if rest.starts_with('/') => rest.to_owned(),
            _ => return Err(404),
        }
    };
    let path = normalize(&raw).map_err(|e| status_of(&e))?;
    Ok(Target { raw, path })
}

/// Only loopback host names are served (blocks DNS-rebinding from browsers).
pub(crate) fn host_ok(host: Option<&str>) -> bool {
    let Some(h) = host else { return false };
    let name = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        h.rsplit_once(':').map_or(h, |(n, port)| if port.bytes().all(|b| b.is_ascii_digit()) { n } else { h })
    };
    matches!(name.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1")
}

/// macOS's kernel WebDAV client (`webdavfs_agent`).
///
/// It must not be told the volume size: when the pre-mount quota `PROPFIND` yields a non-zero
/// size, the webdav kext enables statfs-from-server, and XNU's `mount_common` then asks the new
/// mount for `f_fssubtype` *inside* `mount(2)`. webdav's `getattr` forwards that as
/// `WEBDAV_STATFS` to its agent, which is the very process blocked in `mount(2)`, so the kernel
/// waits out 9 x 10 s receive timeouts: every mount stalls ~90 s
/// (`webdav_sendmsg: sock_receive() timeout. vnop: 15`). Without a size, the kext marks the
/// volume `VOL_CAP_FMT_NO_VOLUME_SIZES` and mounts at once. Withholding the size only during the
/// mount does not help: the kext then disables server statfs for the life of the mount.
/// Other clients still receive RFC 4331 and legacy quota properties.
fn is_macos_webdavfs(req: &Request) -> bool {
    req.header("user-agent").is_some_and(|ua| ua.starts_with("WebDAVFS/"))
}

fn destination(req: &Request, prefix: &str) -> Result<Target, u16> {
    let d = req.header("destination").ok_or(400u16)?;
    if let Some((_, rest)) = d.split_once("://") {
        let authority = rest.split('/').next().unwrap_or("");
        if !host_ok(Some(authority)) {
            return Err(502);
        }
    } else if !d.starts_with('/') {
        return Err(400);
    }
    resolve(d, prefix)
}

fn overwrite(req: &Request) -> bool {
    !req.header("overwrite").is_some_and(|v| v.trim().eq_ignore_ascii_case("F"))
}

fn if_header(req: &Request) -> Option<&str> {
    req.header("if")
}

fn etag(e: &FileEntry) -> String {
    format!("\"{:x}-{:x}\"", e.size, e.mtime_ms)
}

async fn stat_any(ctx: &Ctx, path: &str) -> Result<FileEntry, VfsError> {
    if is_macos_metadata_path(path) {
        return ctx.meta.stat(path).ok_or(VfsError::NotFound);
    }
    ctx.vfs.stat(path).await
}

/// Entry point: run one request and write its response.
pub(crate) async fn handle<R, W>(ctx: &Ctx, req: &Request, r: &mut R, w: &mut W) -> io::Result<bool>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let mut body = match Body::for_request(req) {
        Ok(b) => b,
        Err(_) => {
            write_head(w, 400, &[], 0, true).await?;
            w.flush().await?;
            return Ok(false);
        }
    };
    // Finder never sends Origin; browsers do. Combined with the Host check this keeps web pages
    // from reaching the server even through DNS rebinding.
    let reply = if req.header("origin").is_some() {
        simple(403)
    } else if !host_ok(req.header("host")) {
        simple(400)
    } else if !ctx.creds.verify(req.header("authorization")) {
        with(401, vec![("WWW-Authenticate", REALM_HEADER.into())], Vec::new())
    } else {
        dispatch(ctx, req, &mut body, r, w).await?
    };
    let mut keep = !req.wants_close();
    match reply {
        Reply::Streamed { keep: k } => keep &= k && body.discard(r, MAX_DISCARD).await,
        Reply::Simple { status, mut headers, body: content, omit_body } => {
            keep &= body.discard(r, MAX_DISCARD).await;
            if status == 405 || status == 501 {
                headers.push(("Allow", ALLOW.into()));
            }
            let refs: Vec<(&str, String)> = headers.into_iter().collect();
            write_head(w, status, &refs, content.len() as u64, !keep).await?;
            if !omit_body {
                w.write_all(&content).await?;
            }
        }
    }
    w.flush().await?;
    Ok(keep)
}

async fn dispatch<R, W>(ctx: &Ctx, req: &Request, body: &mut Body, r: &mut R, w: &mut W) -> io::Result<Reply>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if req.method == "OPTIONS" {
        return Ok(with(
            200,
            vec![("DAV", "1, 2".into()), ("MS-Author-Via", "DAV".into()), ("Allow", ALLOW.into())],
            Vec::new(),
        ));
    }
    let target = match resolve(&req.target, &ctx.prefix) {
        Ok(t) => t,
        Err(s) => return Ok(simple(s)),
    };
    Ok(match req.method.as_str() {
        "PROPFIND" => propfind(ctx, req, &target, body, r, w).await?,
        "GET" => return get(ctx, req, &target, false, w).await,
        "HEAD" => return get(ctx, req, &target, true, w).await,
        "PUT" => return put(ctx, req, &target, body, r, w).await,
        "MKCOL" => mkcol(ctx, req, &target, body, r, w).await?,
        "DELETE" => delete(ctx, req, &target).await,
        "MOVE" => move_(ctx, req, &target).await,
        "COPY" => copy(ctx, req, &target).await,
        "LOCK" => lock(ctx, req, &target, body, r, w).await?,
        "UNLOCK" => unlock(ctx, req, &target),
        "POST" | "PATCH" | "PROPPATCH" | "TRACE" | "CONNECT" => simple(405),
        _ => simple(501),
    })
}

// ---- PROPFIND ---------------------------------------------------------------------------------

/// Href for a virtual path under the server's prefix.
fn href(prefix: &str, path: &str) -> String {
    if prefix.is_empty() {
        encode_href(path)
    } else if path == "/" {
        format!("{}/", encode_href(prefix))
    } else {
        encode_href(&format!("{prefix}{path}"))
    }
}

fn lock_discovery(lock: Option<&Lock>, prefix: &str) -> String {
    match lock {
        None => "<D:lockdiscovery/>".into(),
        Some(l) => format!("<D:lockdiscovery>{}</D:lockdiscovery>", active_lock(l, prefix)),
    }
}

fn active_lock(l: &Lock, prefix: &str) -> String {
    format!(
        "<D:activelock><D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope>\
         <D:depth>{}</D:depth><D:owner>{}</D:owner><D:timeout>Second-{}</D:timeout>\
         <D:locktoken><D:href>{}</D:href></D:locktoken><D:lockroot><D:href>{}</D:href></D:lockroot></D:activelock>",
        if l.infinite { "infinity" } else { "0" },
        xml_escape(&l.owner),
        l.timeout.as_secs(),
        xml_escape(&l.token),
        xml_escape(&href(prefix, &l.root)),
    )
}

/// Which properties a PROPFIND asked for.
#[derive(Debug, PartialEq, Eq)]
enum PropRequest {
    /// `allprop`, `propname` (answered with values) or an empty body.
    All,
    /// Requested properties as `(local name, raw tag)`; the raw tag is echoed for unknown ones.
    Named(Vec<(String, String)>),
}

fn local_name(tag: &str) -> &str {
    let name = tag.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
    name.rsplit(':').next().unwrap_or(name)
}

fn parse_propfind(body: &[u8]) -> PropRequest {
    let text = String::from_utf8_lossy(body);
    let mut named = Vec::new();
    let mut in_prop = false;
    for chunk in text.split('<').skip(1) {
        let Some((tag, _)) = chunk.split_once('>') else { continue };
        let tag = tag.trim();
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(close) = tag.strip_prefix('/') {
            if local_name(close) == "prop" {
                in_prop = false;
            }
            continue;
        }
        let name = local_name(tag);
        if in_prop {
            named.push((name.to_owned(), tag.trim_end_matches('/').trim().to_owned()));
            if named.len() >= 64 {
                break;
            }
        } else if name == "prop" {
            in_prop = true;
        }
    }
    if named.is_empty() {
        PropRequest::All
    } else {
        PropRequest::Named(named)
    }
}

/// Live properties of `e` as `(local name, element)`.
fn live_props(e: &FileEntry, lock: Option<&Lock>, quota: Option<&StorageSummary>, prefix: &str) -> Vec<(&'static str, String)> {
    let mut v = vec![
        ("displayname", format!("<D:displayname>{}</D:displayname>", xml_escape(&e.name))),
        ("getlastmodified", format!("<D:getlastmodified>{}</D:getlastmodified>", http_date(e.mtime_ms))),
        ("creationdate", format!("<D:creationdate>{}</D:creationdate>", iso8601(e.mtime_ms))),
    ];
    if e.is_dir {
        v.push(("resourcetype", "<D:resourcetype><D:collection/></D:resourcetype>".into()));
    } else {
        let mime = if e.mime.is_empty() { "application/octet-stream" } else { e.mime.as_str() };
        v.push(("resourcetype", "<D:resourcetype/>".into()));
        v.push(("getcontentlength", format!("<D:getcontentlength>{}</D:getcontentlength>", e.size)));
        v.push(("getcontenttype", format!("<D:getcontenttype>{}</D:getcontenttype>", xml_escape(mime))));
        v.push(("getetag", format!("<D:getetag>{}</D:getetag>", xml_escape(&etag(e)))));
    }
    v.push((
        "supportedlock",
        "<D:supportedlock><D:lockentry><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockentry></D:supportedlock>".into(),
    ));
    v.push(("lockdiscovery", lock_discovery(lock, prefix)));
    if let Some(q) = quota {
        v.push(("quota-available-bytes", format!("<D:quota-available-bytes>{}</D:quota-available-bytes>", q.free_bytes)));
        v.push(("quota-used-bytes", format!("<D:quota-used-bytes>{}</D:quota-used-bytes>", q.used_bytes)));
        // Pre-RFC 4331 draft properties, in 512-byte blocks, still requested by macOS webdavfs.
        let total = q.used_bytes.saturating_add(q.free_bytes).max(q.total_bytes);
        v.push(("quota", format!("<D:quota>{}</D:quota>", total / 512)));
        v.push(("quotaused", format!("<D:quotaused>{}</D:quotaused>", q.used_bytes / 512)));
    }
    v
}

fn prop_response(e: &FileEntry, lock: Option<&Lock>, quota: Option<&StorageSummary>, req: &PropRequest, prefix: &str) -> String {
    let mut href = href(prefix, &e.path);
    if e.is_dir && !href.ends_with('/') {
        href.push('/');
    }
    let live = live_props(e, lock, quota, prefix);
    let (found, missing): (String, String) = match req {
        PropRequest::All => (live.into_iter().map(|(_, x)| x).collect(), String::new()),
        PropRequest::Named(names) => {
            let mut found = String::new();
            let mut missing = String::new();
            for (name, raw) in names {
                match live.iter().find(|(n, _)| n == name) {
                    Some((_, x)) => found.push_str(x),
                    None => missing.push_str(&format!("<{raw}/>")),
                }
            }
            (found, missing)
        }
    };
    let mut out = format!("<D:response><D:href>{href}</D:href>");
    if !found.is_empty() {
        out.push_str(&format!("<D:propstat><D:prop>{found}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>"));
    }
    if !missing.is_empty() {
        out.push_str(&format!("<D:propstat><D:prop>{missing}</D:prop><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat>"));
    }
    out.push_str("</D:response>");
    out
}

async fn propfind<R, W>(ctx: &Ctx, req: &Request, t: &Target, body: &mut Body, r: &mut R, w: &mut W) -> io::Result<Reply>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let depth1 = match req.header("depth").map(str::trim) {
        Some("0") => false,
        Some("1") => true,
        _ => {
            return Ok(xml(
                403,
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:error xmlns:D=\"DAV:\"><D:propfind-finite-depth/></D:error>".into(),
                Vec::new(),
            ))
        }
    };
    let wanted = match body.read_small(r, w, MAX_XML_BODY).await {
        Ok(b) => parse_propfind(&b),
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => return Ok(simple(413)),
        Err(_) => return Ok(Reply::Streamed { keep: false }),
    };
    let entry = match stat_any(ctx, &t.path).await {
        Ok(e) => e,
        Err(e) => return Ok(simple(status_of(&e))),
    };
    let quota = if t.path == "/" && !is_macos_webdavfs(req) { ctx.vfs.storage_summary().await.ok() } else { None };
    let listing = if depth1 && entry.is_dir && !is_macos_metadata_path(&t.path) {
        match ctx.vfs.list_all(&t.path).await {
            Ok(c) => Some(c),
            Err(e) => return Ok(simple(status_of(&e))),
        }
    } else {
        None
    };
    let meta_children = if depth1 && entry.is_dir { ctx.meta.children(&t.path) } else { Vec::new() };
    // Real phone files with Finder-metadata names are shadowed by the in-memory store.
    let children: Vec<&FileEntry> = listing
        .iter()
        .flat_map(|l| l.iter())
        .filter(|c| !is_macos_metadata_name(&c.name))
        .chain(meta_children.iter())
        .collect();
    // One lock-table sweep for the whole response.
    let locks = ctx.locks.snapshot();
    let response = |e: &FileEntry, quota: Option<&StorageSummary>| {
        prop_response(e, active_in(&locks, &e.path), quota, &wanted, &ctx.prefix)
    };
    // The body is streamed in bounded pieces instead of one string sized by the directory: a
    // first pass only measures it for Content-Length, the second formats and writes it.
    let first = response(&entry, quota.as_ref());
    let total = children
        .iter()
        .fold(MULTISTATUS_OPEN.len() + first.len() + MULTISTATUS_CLOSE.len(), |n, c| n + response(c, None).len());
    write_head(w, 207, &[("Content-Type", XML_CONTENT_TYPE.into())], total as u64, req.wants_close()).await?;
    let mut out = String::with_capacity(PROPFIND_FLUSH + 4096);
    out.push_str(MULTISTATUS_OPEN);
    out.push_str(&first);
    for c in &children {
        out.push_str(&response(c, None));
        if out.len() >= PROPFIND_FLUSH {
            w.write_all(out.as_bytes()).await?;
            out.clear();
        }
    }
    out.push_str(MULTISTATUS_CLOSE);
    w.write_all(out.as_bytes()).await?;
    Ok(Reply::Streamed { keep: true })
}

fn active_in<'l>(locks: &'l [Lock], path: &str) -> Option<&'l Lock> {
    locks.iter().find(|l| covers(l, path))
}

// ---- GET / HEAD -------------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
enum Range {
    Full,
    Part(u64, u64),
    Unsatisfiable,
}

/// Single `bytes=` range; anything unparsable or multi-range is served in full.
fn parse_range(header: Option<&str>, size: u64) -> Range {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else { return Range::Full };
    if spec.contains(',') {
        return Range::Full;
    }
    let Some((a, b)) = spec.split_once('-') else { return Range::Full };
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        let Ok(n) = b.parse::<u64>() else { return Range::Full };
        if n == 0 || size == 0 {
            return Range::Unsatisfiable;
        }
        return Range::Part(size - n.min(size), size - 1);
    }
    let Ok(start) = a.parse::<u64>() else { return Range::Full };
    let end = if b.is_empty() {
        u64::MAX
    } else {
        match b.parse::<u64>() {
            Ok(e) if e >= start => e,
            _ => return Range::Full,
        }
    };
    if start >= size {
        return Range::Unsatisfiable;
    }
    Range::Part(start, end.min(size - 1))
}

async fn get<W: AsyncWrite + Unpin + Send>(ctx: &Ctx, req: &Request, t: &Target, head: bool, w: &mut W) -> io::Result<Reply> {
    // Finder reads a file in many range requests; each one must finish on one route.
    let _busy = ctx.vfs.busy_guard();
    if is_macos_metadata_path(&t.path) {
        return Ok(match ctx.meta.get(&t.path) {
            Some((data, mtime)) => Reply::Simple {
                status: 200,
                headers: vec![("Content-Type", "application/octet-stream".into()), ("Last-Modified", http_date(mtime))],
                body: data,
                omit_body: head,
            },
            None if ctx.meta.stat(&t.path).is_some() => Reply::Simple { status: 200, headers: Vec::new(), body: Vec::new(), omit_body: head },
            None => simple(404),
        });
    }
    let entry = match ctx.vfs.stat(&t.path).await {
        Ok(e) => e,
        Err(e) => return Ok(simple(status_of(&e))),
    };
    if entry.is_dir {
        return Ok(Reply::Simple {
            status: 200,
            headers: vec![("Content-Type", "text/plain; charset=utf-8".into())],
            body: Vec::new(),
            omit_body: head,
        });
    }
    let size = entry.size;
    let mime = if entry.mime.is_empty() { "application/octet-stream".to_owned() } else { entry.mime.clone() };
    let mut headers: Vec<(&str, String)> = vec![
        ("Content-Type", mime),
        ("Last-Modified", http_date(entry.mtime_ms)),
        ("ETag", etag(&entry)),
        ("Accept-Ranges", "bytes".into()),
    ];
    let (status, start, end_excl) = match parse_range(req.header("range"), size) {
        Range::Full => (200, 0, size),
        Range::Part(a, b) => {
            headers.push(("Content-Range", format!("bytes {a}-{b}/{size}")));
            (206, a, b + 1)
        }
        Range::Unsatisfiable => {
            return Ok(with(416, vec![("Content-Range", format!("bytes */{size}"))], Vec::new()));
        }
    };
    let close = req.wants_close();
    write_head(w, status, &headers, end_excl - start, close).await?;
    if head || start == end_excl {
        return Ok(Reply::Streamed { keep: true });
    }
    // Up to GET_PREFETCH reads in flight while earlier chunks are written to the socket. They
    // run in this task, so a dropped connection cancels them.
    let v: &dyn VfsBackend = &*ctx.vfs;
    let path = t.path.as_str();
    let want = |off: u64| (end_excl - off).min(MAX_CHUNK as u64) as u32;
    let mut window: Window<'_, Result<ReadChunk, VfsError>> = Window::new(GET_PREFETCH);
    let mut lens: VecDeque<u32> = VecDeque::with_capacity(GET_PREFETCH);
    let mut next = start;
    loop {
        while !window.is_full() && next < end_excl {
            let len = want(next);
            window.push(v.read(path, next, len)).await;
            lens.push_back(len);
            next += u64::from(len);
        }
        let (Some(got), Some(len)) = (window.next().await, lens.pop_front()) else { break };
        let chunk = match got {
            Ok(c) if c.data.len() == len as usize && c.total_size == size => c,
            // Headers are out; the only honest signal left is closing the connection.
            _ => return Ok(Reply::Streamed { keep: false }),
        };
        w.write_all(&chunk.data).await?;
    }
    Ok(Reply::Streamed { keep: true })
}

// ---- PUT --------------------------------------------------------------------------------------

async fn put<R, W>(ctx: &Ctx, req: &Request, t: &Target, body: &mut Body, r: &mut R, w: &mut W) -> io::Result<Reply>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if t.path == "/" {
        return Ok(simple(405));
    }
    // First body byte through write_commit: the phone drops a replaced session's staged file.
    let _busy = ctx.vfs.busy_guard();
    if !ctx.locks.may_modify(&t.path, false, if_header(req)) {
        return Ok(simple(423));
    }
    if is_macos_metadata_path(&t.path) {
        let data = match body.read_small(r, w, ctx.meta.cap()).await {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::InvalidInput => return Ok(simple(507)),
            Err(_) => return Ok(Reply::Streamed { keep: false }),
        };
        let existed = ctx.meta.stat(&t.path).is_some();
        return Ok(match ctx.meta.put(&t.path, data) {
            Ok(()) => simple(if existed { 204 } else { 201 }),
            Err(_) => simple(507),
        });
    }
    let existed = match ctx.vfs.stat(&t.path).await {
        Ok(e) if e.is_dir => return Ok(simple(405)),
        Ok(_) => true,
        Err(VfsError::NotFound) => false,
        Err(e) => return Ok(simple(status_of(&e))),
    };
    // macOS webdavfs announces the size of chunked uploads in X-Expected-Entity-Length.
    let expected = body
        .declared_len
        .or_else(|| req.header("x-expected-entity-length").and_then(|v| v.trim().parse().ok()))
        .unwrap_or(0);
    let id = match ctx.vfs.write_open(&t.path, expected, true).await {
        Ok(id) => id,
        Err(VfsError::NotFound) => return Ok(simple(409)), // parent collection missing
        Err(e) => return Ok(simple(status_of(&e))),
    };
    // A dropped connection drops this future: the guard then aborts the staged write.
    let mut staged = AbortWriteOnDrop::new(Arc::clone(&ctx.vfs), id);
    body.begin(w).await?;
    let result = put_body(&*ctx.vfs, id, body, r).await;
    let reply = match result {
        Ok(()) => match ctx.vfs.write_commit(id).await {
            Ok(_) => simple(if existed { 204 } else { 201 }),
            Err(e) => simple(status_of(&e)),
        },
        Err(e) => {
            let _ = ctx.vfs.write_abort(id).await;
            match e {
                PutError::Body => Reply::Streamed { keep: false },
                PutError::Vfs(e) => simple(status_of(&e)),
            }
        }
    };
    staged.disarm();
    Ok(reply)
}

enum PutError {
    /// The request body could not be read; the connection is unusable.
    Body,
    Vfs(VfsError),
}

/// Streams the request body into staged write `id`, PUT_WINDOW chunks in flight in offset order.
async fn put_body<R>(vfs: &dyn VfsBackend, id: u32, body: &mut Body, r: &mut R) -> Result<(), PutError>
where
    R: AsyncBufRead + Unpin + Send,
{
    let mut window: Window<'_, Result<Vec<u8>, VfsError>> = Window::new(PUT_WINDOW);
    let mut spare: Vec<Vec<u8>> = Vec::new();
    let mut offset: u64 = 0;
    let mut eof = false;
    loop {
        while !eof && !window.is_full() {
            let mut buf = spare.pop().unwrap_or_else(|| vec![0u8; MAX_CHUNK]);
            let n = body.read_full(r, &mut buf).await.map_err(|_| PutError::Body)?;
            if n == 0 {
                eof = true;
                break;
            }
            if n < MAX_CHUNK {
                // A short frame may be sent ahead of full chunks still queued: let those land
                // first so the phone sees offsets in order.
                while let Some(done) = window.next().await {
                    spare.push(done.map_err(PutError::Vfs)?);
                }
            }
            let at = offset;
            window
                .push(Box::pin(async move {
                    let res = vfs.write_chunk(id, at, &buf[..n]).await;
                    res.map(|()| buf)
                }))
                .await;
            offset += n as u64;
        }
        match window.next().await {
            Some(done) => spare.push(done.map_err(PutError::Vfs)?),
            None => return Ok(()),
        }
    }
}

// ---- MKCOL / DELETE ---------------------------------------------------------------------------

async fn mkcol<R, W>(ctx: &Ctx, req: &Request, t: &Target, body: &mut Body, r: &mut R, w: &mut W) -> io::Result<Reply>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if body.is_chunked() || body.declared_len.unwrap_or(0) > 0 {
        let _ = body.read_small(r, w, MAX_XML_BODY).await;
        return Ok(simple(415));
    }
    if !ctx.locks.may_modify(&t.path, false, if_header(req)) {
        return Ok(simple(423));
    }
    if is_macos_metadata_path(&t.path) {
        return Ok(simple(if ctx.meta.mkdir(&t.path) { 201 } else { 405 }));
    }
    match ctx.vfs.stat(&t.path).await {
        Ok(_) => return Ok(simple(405)),
        Err(VfsError::NotFound) => {}
        Err(e) => return Ok(simple(status_of(&e))),
    }
    Ok(match ctx.vfs.mkdir(&t.path).await {
        Ok(()) => simple(201),
        Err(VfsError::NotFound) => simple(409),
        Err(VfsError::Conflict) => simple(405),
        Err(e) => simple(status_of(&e)),
    })
}

async fn delete(ctx: &Ctx, req: &Request, t: &Target) -> Reply {
    if is_protected(&t.raw) || t.path == "/" {
        return simple(403);
    }
    if is_macos_metadata_path(&t.path) {
        return simple(if ctx.meta.delete(&t.path) { 204 } else { 404 });
    }
    if !ctx.locks.may_modify(&t.path, true, if_header(req)) {
        return simple(423);
    }
    match ctx.vfs.delete(&t.path, true).await {
        Ok(()) => {
            ctx.meta.forget_under(&t.path);
            ctx.locks.forget(&t.path);
            simple(204)
        }
        Err(e) => simple(status_of(&e)),
    }
}

// ---- MOVE / COPY ------------------------------------------------------------------------------

/// Uploads in-memory bytes to the phone through a staged write.
async fn write_bytes(ctx: &Ctx, path: &str, data: &[u8], overwrite: bool) -> Result<(), VfsError> {
    let id = ctx.vfs.write_open(path, data.len() as u64, overwrite).await?;
    for (i, chunk) in data.chunks(MAX_CHUNK).enumerate() {
        if let Err(e) = ctx.vfs.write_chunk(id, (i * MAX_CHUNK) as u64, chunk).await {
            let _ = ctx.vfs.write_abort(id).await;
            return Err(e);
        }
    }
    ctx.vfs.write_commit(id).await.map(drop)
}

/// `overwrite` replaces an existing destination file in the phone's atomic staged commit.
async fn copy_file(ctx: &Ctx, src: &FileEntry, dest: &str, overwrite: bool) -> Result<(), VfsError> {
    let id = ctx.vfs.write_open(dest, src.size, overwrite).await?;
    let mut offset = 0u64;
    let result = async {
        while offset < src.size {
            let len = (src.size - offset).min(MAX_CHUNK as u64) as u32;
            let c = ctx.vfs.read(&src.path, offset, len).await?;
            if c.data.len() != len as usize || c.total_size != src.size {
                return Err(VfsError::Conflict);
            }
            ctx.vfs.write_chunk(id, offset, &c.data).await?;
            offset += u64::from(len);
        }
        Ok(())
    }
    .await;
    match result {
        Ok(()) => ctx.vfs.write_commit(id).await.map(drop),
        Err(e) => {
            let _ = ctx.vfs.write_abort(id).await;
            Err(e)
        }
    }
}

fn copy_tree<'a>(
    ctx: &'a Ctx,
    src: FileEntry,
    dest: String,
    deep: bool,
    overwrite: bool,
    budget: &'a mut usize,
) -> Pin<Box<dyn Future<Output = Result<(), VfsError>> + Send + 'a>> {
    Box::pin(async move {
        *budget = budget.checked_sub(1).ok_or(VfsError::TooLarge)?;
        if !src.is_dir {
            return copy_file(ctx, &src, &dest, overwrite).await;
        }
        ctx.vfs.mkdir(&dest).await?;
        if deep {
            let children = ctx.vfs.list_all(&src.path).await?;
            for child in children.iter() {
                if is_macos_metadata_name(&child.name) {
                    continue;
                }
                let d = join(&dest, &child.name);
                copy_tree(ctx, child.clone(), d, true, false, budget).await?;
            }
        }
        Ok(())
    })
}

/// Outcome of the shared MOVE/COPY preconditions.
struct Prepared {
    dest: Target,
    /// The destination existed (so success is 204, not 201).
    existed: bool,
    /// An existing destination file is still there and must be replaced by the second step
    /// itself (`overwrite = true`), never deleted ahead of it: if the rename or staged write then
    /// fails, the old file survives.
    replace: bool,
}

/// Shared MOVE/COPY preconditions.
async fn prepare_transfer(ctx: &Ctx, req: &Request, src: &Target, src_is_dir: bool, is_move: bool) -> Result<Prepared, u16> {
    let dest = destination(req, &ctx.prefix)?;
    if dest.path == src.path {
        return Err(403);
    }
    if is_protected(&dest.raw) || dest.path == "/" || (is_move && (is_protected(&src.raw) || src.path == "/")) {
        return Err(403);
    }
    if is_within(&dest.path, &src.path) {
        return Err(403); // into its own subtree
    }
    if is_within(&src.path, &dest.path) {
        return Err(403); // onto an ancestor: replacing it would delete the source
    }
    if !ctx.locks.may_modify(&dest.path, true, if_header(req)) || (is_move && !ctx.locks.may_modify(&src.path, true, if_header(req))) {
        return Err(423);
    }
    let dest_is_dir = match stat_any(ctx, &dest.path).await {
        Ok(e) => Some(e.is_dir),
        Err(VfsError::NotFound) => None,
        Err(e) => return Err(status_of(&e)),
    };
    let existed = dest_is_dir.is_some();
    if existed && !overwrite(req) {
        return Err(412);
    }
    let dest_meta = is_macos_metadata_path(&dest.path);
    // File over file on the phone: the phone replaces it atomically in the same call.
    let replace = dest_is_dir == Some(false) && !src_is_dir && !dest_meta;
    if existed && !replace {
        // Directories (and in-memory metadata) cannot be replaced in one step.
        let removed = if dest_meta {
            ctx.meta.delete(&dest.path);
            Ok(())
        } else {
            ctx.vfs.delete(&dest.path, true).await
        };
        removed.map_err(|e| status_of(&e))?;
        ctx.locks.forget(&dest.path);
    }
    Ok(Prepared { dest, existed, replace })
}

async fn move_(ctx: &Ctx, req: &Request, src: &Target) -> Reply {
    // First staged chunk through commit: a route upgrade between chunks drops the staged file.
    let _busy = ctx.vfs.busy_guard();
    let src_meta = is_macos_metadata_path(&src.path);
    let src_is_dir = if !src_meta {
        match ctx.vfs.stat(&src.path).await {
            Ok(e) => e.is_dir,
            Err(e) => return simple(status_of(&e)),
        }
    } else {
        match ctx.meta.stat(&src.path) {
            Some(e) => e.is_dir,
            None => return simple(404),
        }
    };
    let Prepared { dest, existed, replace } = match prepare_transfer(ctx, req, src, src_is_dir, true).await {
        Ok(v) => v,
        Err(s) => return simple(s),
    };
    let dest_meta = is_macos_metadata_path(&dest.path);
    let result = match (src_meta, dest_meta) {
        (true, true) => {
            if ctx.meta.rename(&src.path, &dest.path) {
                Ok(())
            } else {
                Err(VfsError::InsufficientStorage)
            }
        }
        // Safe-save via `.TemporaryItems`: the finished file leaves memory for the phone.
        (true, false) => match ctx.meta.get(&src.path) {
            Some((data, _)) => {
                let r = write_bytes(ctx, &dest.path, &data, replace).await;
                if r.is_ok() {
                    ctx.meta.delete(&src.path);
                }
                r
            }
            None => Err(VfsError::Conflict), // metadata collections stay in memory
        },
        // Phone content is never pulled into the metadata store.
        (false, true) => Err(VfsError::Forbidden),
        (false, false) => {
            let r = ctx.vfs.rename(&src.path, &dest.path, replace).await;
            if r.is_ok() {
                ctx.meta.forget_under(&src.path);
            }
            r
        }
    };
    match result {
        Ok(()) => {
            ctx.locks.forget(&src.path);
            if replace {
                ctx.locks.forget(&dest.path);
            }
            simple(if existed { 204 } else { 201 })
        }
        Err(VfsError::NotFound) => simple(409),
        Err(e) => simple(status_of(&e)),
    }
}

async fn copy(ctx: &Ctx, req: &Request, src: &Target) -> Reply {
    // First read through the last commit, as for PUT.
    let _busy = ctx.vfs.busy_guard();
    let deep = !req.header("depth").is_some_and(|d| d.trim() == "0");
    let src_entry = match stat_any(ctx, &src.path).await {
        Ok(e) => e,
        Err(e) => return simple(status_of(&e)),
    };
    let Prepared { dest, existed, replace } = match prepare_transfer(ctx, req, src, src_entry.is_dir, false).await {
        Ok(v) => v,
        Err(s) => return simple(s),
    };
    let result = match (is_macos_metadata_path(&src.path), is_macos_metadata_path(&dest.path)) {
        (true, true) => match ctx.meta.get(&src.path) {
            Some((data, _)) => ctx.meta.put(&dest.path, data).map_err(|_| VfsError::InsufficientStorage),
            None => Ok(()),
        },
        (true, false) => match ctx.meta.get(&src.path) {
            Some((data, _)) => write_bytes(ctx, &dest.path, &data, replace).await,
            None => Err(VfsError::Conflict),
        },
        (false, true) => Err(VfsError::Forbidden),
        (false, false) => {
            let mut budget = MAX_COPY_ENTRIES;
            copy_tree(ctx, src_entry, dest.path.clone(), deep, replace, &mut budget).await
        }
    };
    match result {
        Ok(()) => {
            if replace {
                ctx.locks.forget(&dest.path);
            }
            simple(if existed { 204 } else { 201 })
        }
        Err(VfsError::NotFound) => simple(409),
        Err(e) => simple(status_of(&e)),
    }
}

// ---- LOCK / UNLOCK ----------------------------------------------------------------------------

fn parse_timeout(header: Option<&str>) -> Duration {
    let first = header.and_then(|h| h.split(',').next()).map(str::trim).unwrap_or("");
    match first.strip_prefix("Second-").and_then(|n| n.parse::<u64>().ok()) {
        Some(n) => Duration::from_secs(n.max(1)).min(MAX_TIMEOUT),
        None => MAX_TIMEOUT,
    }
}

/// Text content of the `<owner>` element (tags stripped), at most 256 chars.
fn owner_text(body: &str) -> String {
    let Some(start) = body.find("owner>").map(|i| i + "owner>".len()) else { return String::new() };
    let rest = &body[start..];
    let inner = match rest.find("owner>") {
        Some(end) => rest[..end].rfind('<').map_or(&rest[..end], |lt| &rest[..lt]),
        None => "",
    };
    let mut out = String::new();
    let mut in_tag = false;
    for c in inner.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.trim().chars().take(256).collect()
}

fn lock_reply(status: u16, l: &Lock, prefix: &str) -> Reply {
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:prop xmlns:D=\"DAV:\"><D:lockdiscovery>{}</D:lockdiscovery></D:prop>",
        active_lock(l, prefix)
    );
    xml(status, body, vec![("Lock-Token", format!("<{}>", l.token))])
}

async fn lock<R, W>(ctx: &Ctx, req: &Request, t: &Target, body: &mut Body, r: &mut R, w: &mut W) -> io::Result<Reply>
where
    R: AsyncBufRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let content = match body.read_small(r, w, MAX_XML_BODY).await {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => return Ok(simple(413)),
        Err(_) => return Ok(Reply::Streamed { keep: false }),
    };
    let timeout = parse_timeout(req.header("timeout"));
    if content.iter().all(u8::is_ascii_whitespace) {
        // Refresh: the token comes in the If header.
        let token = if_header(req).map(tokens_in).and_then(|t| t.first().map(|s| (*s).to_owned()));
        return Ok(match token.map(|tk| ctx.locks.refresh(&tk, timeout)) {
            Some(Ok(l)) => lock_reply(200, &l, &ctx.prefix),
            Some(Err(_)) => simple(412),
            None => simple(400),
        });
    }
    let text = String::from_utf8_lossy(&content);
    let infinite = !req.header("depth").is_some_and(|d| d.trim() == "0");
    // RFC 4918 §9.10.4: locking an unmapped URL creates an empty resource.
    let created = match stat_any(ctx, &t.path).await {
        Ok(_) => false,
        Err(VfsError::NotFound) => {
            if t.path == "/" {
                return Ok(simple(409));
            }
            let made = if is_macos_metadata_path(&t.path) {
                ctx.meta.put(&t.path, Vec::new()).map_err(|_| VfsError::InsufficientStorage)
            } else {
                let _busy = ctx.vfs.busy_guard();
                write_bytes(ctx, &t.path, &[], false).await
            };
            match made {
                Ok(()) => true,
                Err(VfsError::NotFound) => return Ok(simple(409)),
                Err(e) => return Ok(simple(status_of(&e))),
            }
        }
        Err(e) => return Ok(simple(status_of(&e))),
    };
    Ok(match ctx.locks.lock(&t.path, infinite, &owner_text(&text), timeout) {
        Ok(l) => lock_reply(if created { 201 } else { 200 }, &l, &ctx.prefix),
        Err(LockError::Locked) => simple(423),
        Err(_) => simple(503),
    })
}

fn unlock(ctx: &Ctx, req: &Request, t: &Target) -> Reply {
    let token = req.header("lock-token").map(tokens_in).and_then(|t| t.first().map(|s| (*s).to_owned()));
    match token {
        None => simple(400),
        Some(tk) => match ctx.locks.unlock(&tk, &t.path) {
            Ok(()) => simple(204),
            Err(_) => simple(409),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range(None, 10), Range::Full);
        assert_eq!(parse_range(Some("bytes=0-4"), 10), Range::Part(0, 4));
        assert_eq!(parse_range(Some("bytes=5-"), 10), Range::Part(5, 9));
        assert_eq!(parse_range(Some("bytes=-3"), 10), Range::Part(7, 9));
        assert_eq!(parse_range(Some("bytes=-30"), 10), Range::Part(0, 9));
        assert_eq!(parse_range(Some("bytes=8-100"), 10), Range::Part(8, 9));
        assert_eq!(parse_range(Some("bytes=10-"), 10), Range::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=0-"), 0), Range::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=5-2"), 10), Range::Full);
        assert_eq!(parse_range(Some("bytes=0-1,4-5"), 10), Range::Full);
        assert_eq!(parse_range(Some("items=0-1"), 10), Range::Full);
    }

    #[test]
    fn resolves_targets() {
        let t = resolve("http://127.0.0.1:8080/My%20Docs/a.txt?x=1", "").expect("t");
        assert_eq!(t.path, "/My Docs/a.txt");
        assert_eq!(resolve("/sdcard/", "").expect("t").path, "/");
        assert_eq!(resolve("/a/%2e%2e/etc", "").err(), Some(403));
        assert_eq!(resolve("/a/../etc", "").err(), Some(403));
        assert_eq!(resolve("/a%00b", "").err(), Some(400));
        assert_eq!(resolve("/%zz", "").err(), Some(400));
        assert_eq!(resolve("ftp://x/", "").err(), Some(400));

        let p = "/Pixel 8";
        assert_eq!(resolve("/Pixel%208/", p).expect("root").path, "/");
        assert_eq!(resolve("/Pixel%208", p).expect("root").path, "/");
        assert_eq!(resolve("http://localhost:1/Pixel%208/DCIM/a.jpg", p).expect("t").path, "/DCIM/a.jpg");
        assert_eq!(resolve("/Pixel%208/sdcard", p).expect("t").raw, "/sdcard");
        assert_eq!(resolve("/Pixel%2089/x", p).err(), Some(404), "prefix must end at a segment");
        assert_eq!(resolve("/DCIM", p).err(), Some(404));
        assert_eq!(resolve("/Pixel%208/%2e%2e/x", p).err(), Some(403));
        assert_eq!(href(p, "/"), "/Pixel%208/");
        assert_eq!(href(p, "/a b"), "/Pixel%208/a%20b");
        assert_eq!(href("", "/"), "/");
    }

    #[test]
    fn detects_macos_webdavfs() {
        let req = |ua: Option<&str>| Request {
            method: "PROPFIND".into(),
            target: "/".into(),
            http11: true,
            headers: ua.map(|u| vec![("user-agent".to_owned(), u.to_owned())]).unwrap_or_default(),
        };
        assert!(is_macos_webdavfs(&req(Some("WebDAVFS/3.0.0 (03008000) Darwin/27.2.0 (arm64)"))));
        for ua in [None, Some("WebDAVLib/1.3"), Some("Cyberduck/9.1"), Some("curl/8.7.1"), Some("Mozilla WebDAVFS/1")] {
            assert!(!is_macos_webdavfs(&req(ua)), "{ua:?}");
        }
    }

    #[test]
    fn hosts() {
        for h in ["127.0.0.1", "127.0.0.1:5000", "localhost:1", "LOCALHOST", "[::1]:80"] {
            assert!(host_ok(Some(h)), "{h}");
        }
        for h in ["evil.com", "evil.com:5000", "127.0.0.1.evil.com", "192.168.1.2:80"] {
            assert!(!host_ok(Some(h)), "{h}");
        }
        assert!(!host_ok(None));
    }

    #[test]
    fn propfind_bodies() {
        assert_eq!(parse_propfind(b""), PropRequest::All);
        assert_eq!(parse_propfind(br#"<?xml version="1.0"?><D:propfind xmlns:D="DAV:"><D:allprop/></D:propfind>"#), PropRequest::All);
        let body = br#"<?xml version="1.0"?><D:propfind xmlns:D="DAV:"><D:prop><D:getcontentlength/><D:quota/><A:x xmlns:A="urn:a"/></D:prop></D:propfind>"#;
        let PropRequest::Named(n) = parse_propfind(body) else { panic!("named") };
        let names: Vec<&str> = n.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(names, ["getcontentlength", "quota", "x"]);
        assert_eq!(n[2].1, r#"A:x xmlns:A="urn:a""#);

        let e = FileEntry { path: "/a b".into(), name: "a b".into(), is_dir: false, size: 3, mtime_ms: 0, mime: String::new() };
        let x = prop_response(&e, None, None, &PropRequest::Named(n), "");
        assert!(x.contains("<D:getcontentlength>3</D:getcontentlength></D:prop><D:status>HTTP/1.1 200 OK"), "{x}");
        assert!(x.contains(r#"<D:quota/><A:x xmlns:A="urn:a"/></D:prop><D:status>HTTP/1.1 404 Not Found"#), "{x}");
        assert!(!x.contains("displayname"));
    }

    #[test]
    fn owner_and_timeout() {
        let b = "<D:lockinfo><D:owner><D:href>http://me</D:href></D:owner></D:lockinfo>";
        assert_eq!(owner_text(b), "http://me");
        assert_eq!(owner_text("<D:owner/>"), "");
        assert_eq!(parse_timeout(Some("Second-600")), Duration::from_secs(600));
        assert_eq!(parse_timeout(Some("Infinite, Second-4100000000")), MAX_TIMEOUT);
        assert_eq!(parse_timeout(Some("Second-99999")), MAX_TIMEOUT);
    }
}
