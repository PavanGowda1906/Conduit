//! GET and HEAD, with ranges and prefetch.

use super::*;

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

pub(super) async fn get<W: AsyncWrite + Unpin + Send>(ctx: &Ctx, req: &Request, t: &Target, head: bool, w: &mut W) -> io::Result<Reply> {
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
}
