//! Minimal, bounded HTTP/1.1 request parsing and response writing.

use std::io;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_HEAD: u64 = 64 * 1024;
const MAX_HEADERS: usize = 128;
const MAX_CHUNK_LINE: u64 = 1024;

#[derive(Debug)]
pub struct Request {
    pub method: String,
    pub target: String,
    /// `true` for HTTP/1.1 (keep-alive by default), `false` for HTTP/1.0.
    pub http11: bool,
    /// Header names lowercased; order preserved.
    pub headers: Vec<(String, String)>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn wants_close(&self) -> bool {
        match self.header("connection") {
            Some(v) => v.split(',').any(|t| t.trim().eq_ignore_ascii_case("close")),
            None => !self.http11,
        }
    }

    pub fn expects_continue(&self) -> bool {
        self.header("expect").is_some_and(|v| v.trim().eq_ignore_ascii_case("100-continue"))
    }
}

fn bad(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

async fn read_line<R: AsyncBufRead + Unpin>(r: &mut R, max: u64, buf: &mut Vec<u8>) -> io::Result<usize> {
    buf.clear();
    let n = r.take(max).read_until(b'\n', buf).await?;
    if n > 0 && buf.last() != Some(&b'\n') {
        return Err(bad("line too long"));
    }
    while matches!(buf.last(), Some(b'\n' | b'\r')) {
        buf.pop();
    }
    Ok(n)
}

/// Reads one request head. `Ok(None)` on a clean close before any byte.
pub async fn read_head<R: AsyncBufRead + Unpin>(r: &mut R) -> io::Result<Option<Request>> {
    let mut line = Vec::new();
    let mut budget = MAX_HEAD;
    // Tolerate stray CRLFs between pipelined requests (RFC 9112 §2.2).
    let first = loop {
        let n = read_line(r, budget, &mut line).await?;
        if n == 0 {
            return Ok(None);
        }
        budget = budget.saturating_sub(n as u64);
        if !line.is_empty() {
            break String::from_utf8(line.clone()).map_err(|_| bad("non-utf8 request line"))?;
        }
        if budget == 0 {
            return Err(bad("head too large"));
        }
    };
    let mut parts = first.split(' ');
    let (Some(method), Some(target), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(bad("bad request line"));
    };
    let http11 = match version {
        "HTTP/1.1" => true,
        "HTTP/1.0" => false,
        _ => return Err(bad("unsupported http version")),
    };
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) || target.is_empty() {
        return Err(bad("bad request line"));
    }
    let mut headers = Vec::new();
    loop {
        if budget == 0 {
            return Err(bad("head too large"));
        }
        let n = read_line(r, budget, &mut line).await?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "eof in head"));
        }
        budget = budget.saturating_sub(n as u64);
        if line.is_empty() {
            break;
        }
        if headers.len() >= MAX_HEADERS {
            return Err(bad("too many headers"));
        }
        let text = std::str::from_utf8(&line).map_err(|_| bad("non-utf8 header"))?;
        let (k, v) = text.split_once(':').ok_or_else(|| bad("bad header"))?;
        if k.is_empty() || k.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err(bad("bad header name"));
        }
        headers.push((k.to_ascii_lowercase(), v.trim().to_owned()));
    }
    Ok(Some(Request { method: method.to_owned(), target: target.to_owned(), http11, headers }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Length(u64),
    Chunked { in_chunk: u64 },
}

/// Streaming request body (`Content-Length` or `Transfer-Encoding: chunked`).
pub struct Body {
    kind: Kind,
    done: bool,
    expect: bool,
    continued: bool,
    pub declared_len: Option<u64>,
}

impl Body {
    pub fn for_request(req: &Request) -> io::Result<Self> {
        let chunked = match req.header("transfer-encoding") {
            None => false,
            Some(v) if v.eq_ignore_ascii_case("chunked") => true,
            Some(_) => return Err(bad("unsupported transfer-encoding")),
        };
        let len = match req.header("content-length") {
            None => None,
            Some(v) => Some(v.parse::<u64>().map_err(|_| bad("bad content-length"))?),
        };
        if chunked && len.is_some() {
            return Err(bad("both content-length and chunked"));
        }
        let kind = if chunked { Kind::Chunked { in_chunk: 0 } } else { Kind::Length(len.unwrap_or(0)) };
        let done = matches!(kind, Kind::Length(0));
        Ok(Self { kind, done, expect: req.expects_continue(), continued: false, declared_len: len })
    }

    #[cfg(test)]
    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn is_chunked(&self) -> bool {
        matches!(self.kind, Kind::Chunked { .. })
    }

    /// Whether unread bytes may follow on the wire (the client sent or will send a body).
    pub fn client_may_send(&self) -> bool {
        !self.done && (!self.expect || self.continued)
    }

    /// Sends `100 Continue` once, if the client asked for it. Call before reading.
    pub async fn begin<W: AsyncWrite + Unpin>(&mut self, w: &mut W) -> io::Result<()> {
        if self.expect && !self.continued && !self.done {
            w.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
            w.flush().await?;
        }
        self.continued = true;
        Ok(())
    }

    /// Reads up to `buf.len()` body bytes; `0` at the end of the body.
    pub async fn read<R: AsyncBufRead + Unpin>(&mut self, r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        match self.kind {
            Kind::Length(remaining) => {
                let want = (buf.len() as u64).min(remaining) as usize;
                let n = r.read(&mut buf[..want]).await?;
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "body truncated"));
                }
                let left = remaining - n as u64;
                self.kind = Kind::Length(left);
                self.done = left == 0;
                Ok(n)
            }
            Kind::Chunked { mut in_chunk } => {
                let mut line = Vec::new();
                if in_chunk == 0 {
                    read_line(r, MAX_CHUNK_LINE, &mut line).await?;
                    let text = std::str::from_utf8(&line).map_err(|_| bad("bad chunk size"))?;
                    let size_hex = text.split(';').next().unwrap_or("").trim();
                    in_chunk = u64::from_str_radix(size_hex, 16).map_err(|_| bad("bad chunk size"))?;
                    if in_chunk == 0 {
                        // Trailers until an empty line.
                        let mut budget = MAX_HEAD;
                        loop {
                            let n = read_line(r, budget, &mut line).await?;
                            if n == 0 {
                                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "eof in trailers"));
                            }
                            budget = budget.saturating_sub(n as u64);
                            if line.is_empty() {
                                break;
                            }
                            if budget == 0 {
                                return Err(bad("trailers too large"));
                            }
                        }
                        self.done = true;
                        return Ok(0);
                    }
                }
                let want = (buf.len() as u64).min(in_chunk) as usize;
                let n = r.read(&mut buf[..want]).await?;
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "chunk truncated"));
                }
                in_chunk -= n as u64;
                if in_chunk == 0 {
                    read_line(r, 3, &mut line).await?;
                    if !line.is_empty() {
                        return Err(bad("missing chunk terminator"));
                    }
                }
                self.kind = Kind::Chunked { in_chunk };
                Ok(n)
            }
        }
    }

    /// Fills `buf` completely unless the body ends first.
    pub async fn read_full<R: AsyncBufRead + Unpin>(&mut self, r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
        let mut filled = 0;
        while filled < buf.len() {
            let n = self.read(r, &mut buf[filled..]).await?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        Ok(filled)
    }

    /// Whole body into memory, failing with `InvalidInput` beyond `max` bytes.
    pub async fn read_small<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(
        &mut self,
        r: &mut R,
        w: &mut W,
        max: usize,
    ) -> io::Result<Vec<u8>> {
        if let Some(len) = self.declared_len {
            if len > max as u64 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "body too large"));
            }
        }
        self.begin(w).await?;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let n = self.read(r, &mut buf).await?;
            if n == 0 {
                return Ok(out);
            }
            if out.len() + n > max {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "body too large"));
            }
            out.extend_from_slice(&buf[..n]);
        }
    }

    /// Reads and drops the rest of the body if it is small; `false` if the connection must close.
    pub async fn discard<R: AsyncBufRead + Unpin>(&mut self, r: &mut R, max: u64) -> bool {
        if self.done {
            return true;
        }
        if !self.client_may_send() {
            return false; // client is waiting for 100 Continue that will never come
        }
        let mut buf = vec![0u8; 16 * 1024];
        let mut total = 0u64;
        while !self.done {
            match self.read(r, &mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    total += n as u64;
                    if total > max {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
        self.done
    }
}

pub fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        423 => "Locked",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        507 => "Insufficient Storage",
        _ => "Unknown",
    }
}

/// Writes a status line and headers. `Content-Length` is always explicit (no chunked responses).
pub async fn write_head<W: AsyncWrite + Unpin>(
    w: &mut W,
    status: u16,
    headers: &[(&str, String)],
    content_length: u64,
    close: bool,
) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\nServer: Conduit\r\nContent-Length: {content_length}\r\n", reason(status));
    for (k, v) in headers {
        // Header values come from our own formatting; strip CR/LF defensively anyway.
        let v: String = v.chars().filter(|c| *c != '\r' && *c != '\n').collect();
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if close {
        head.push_str("Connection: close\r\n");
    }
    head.push_str("\r\n");
    w.write_all(head.as_bytes()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    async fn parse(raw: &[u8]) -> io::Result<Option<Request>> {
        read_head(&mut BufReader::new(raw)).await
    }

    #[tokio::test]
    async fn parses_heads() {
        let r = parse(b"\r\nPROPFIND /a%20b HTTP/1.1\r\nHost: 127.0.0.1:1\r\nDepth:1\r\n\r\n").await.expect("ok").expect("req");
        assert_eq!((r.method.as_str(), r.target.as_str()), ("PROPFIND", "/a%20b"));
        assert_eq!(r.header("depth"), Some("1"));
        assert!(!r.wants_close());
        assert!(parse(b"").await.expect("eof").is_none());
        assert!(parse(b"GET / HTTP/2\r\n\r\n").await.is_err());
        assert!(parse(b"get / HTTP/1.1\r\n\r\n").await.is_err());
        assert!(parse(b"GET / HTTP/1.1\r\nBad Header: x\r\n\r\n").await.is_err());
        let huge = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(70_000));
        assert!(parse(huge.as_bytes()).await.is_err());
    }

    #[tokio::test]
    async fn decodes_chunked_and_length_bodies() {
        let head = Request {
            method: "PUT".into(),
            target: "/".into(),
            http11: true,
            headers: vec![("transfer-encoding".into(), "chunked".into())],
        };
        let mut b = Body::for_request(&head).expect("body");
        let mut r = BufReader::new(&b"5;ext=1\r\nhello\r\n6\r\n world\r\n0\r\nX-T: 1\r\n\r\n"[..]);
        let mut sink = Vec::new();
        let got = b.read_small(&mut r, &mut sink, 100).await.expect("read");
        assert_eq!(got, b"hello world");
        assert!(b.is_done() && sink.is_empty());

        let head = Request {
            method: "PUT".into(),
            target: "/".into(),
            http11: true,
            headers: vec![("content-length".into(), "3".into()), ("expect".into(), "100-continue".into())],
        };
        let mut b = Body::for_request(&head).expect("body");
        assert!(!b.client_may_send());
        let mut r = BufReader::new(&b"abcEXTRA"[..]);
        let got = b.read_small(&mut r, &mut sink, 100).await.expect("read");
        assert_eq!(got, b"abc");
        assert_eq!(sink, b"HTTP/1.1 100 Continue\r\n\r\n");

        let bad = Request { method: "PUT".into(), target: "/".into(), http11: true, headers: vec![("transfer-encoding".into(), "gzip".into())] };
        assert!(Body::for_request(&bad).is_err());
    }
}
