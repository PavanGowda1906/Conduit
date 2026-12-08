//! WebDAV Class 2 method handlers (RFC 4918) over a [`VfsBackend`]: shared context, request
//! plumbing and dispatch here, one file per verb group below (R-28: a pure move of `dav.rs`).

mod get;
mod lock;
mod propfind;
mod transfer;
mod write;

use get::get;
use lock::{lock, unlock};
use propfind::propfind;
use transfer::{copy, move_};
use write::{delete, mkcol, put};

use crate::auth::{Credentials, REALM_HEADER};
use crate::encode::{encode_href, http_date, iso8601, percent_decode, xml_escape};
use crate::http::{write_head, Body, Request};
use crate::junk::MetaStore;
use crate::locks::{covers, tokens_in, Lock, LockError, LockTable, MAX_TIMEOUT};
use conduit_protocol::vfs::{ReadChunk, MAX_CHUNK};
use conduit_protocol::{FileEntry, StorageSummary};
use conduit_vfs::path::{child_path, is_protected, is_within, normalize};
use conduit_vfs::{is_macos_metadata_name, is_macos_metadata_path, Depth, IfExists, StagedWrite, VfsBackend, VfsError, Window};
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
        // R-18: the phone's user paused or turned off Conduit: unavailable, not a bad gateway.
        e if e.is_phone_refusal() => 503,
        VfsError::Io(std::io::ErrorKind::PermissionDenied) => 403,
        VfsError::Timeout | VfsError::Io(std::io::ErrorKind::TimedOut) => 504,
        VfsError::Remote(_) | VfsError::Protocol(_) | VfsError::Io(_) | VfsError::Transport(_) => 502,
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

#[cfg(test)]
mod tests {
    use super::*;
    use super::propfind::href;

    /// R-18: kinds survive to the HTTP status instead of collapsing into a 502.
    #[test]
    fn typed_errors_map_to_specific_statuses() {
        use conduit_transport::TransportError;
        let full: VfsError = io::Error::from(io::ErrorKind::StorageFull).into();
        assert_eq!(status_of(&full), 507);
        assert_eq!(status_of(&VfsError::from(TransportError::PhonePaused)), 503);
        assert_eq!(status_of(&VfsError::from(TransportError::PhoneOff)), 503);
        assert_eq!(status_of(&VfsError::from(io::Error::from(io::ErrorKind::PermissionDenied))), 403);
        let truncated = VfsError::from(TransportError::Protocol(conduit_protocol::ProtocolError::Truncated));
        assert_eq!(truncated, VfsError::Protocol(conduit_protocol::ProtocolError::Truncated));
        assert_eq!(status_of(&truncated), 502);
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
}
