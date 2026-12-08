//! LOCK and UNLOCK.

use super::*;
use super::propfind::active_lock;
use super::transfer::write_bytes;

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

pub(super) async fn lock<R, W>(ctx: &Ctx, req: &Request, t: &Target, body: &mut Body, r: &mut R, w: &mut W) -> io::Result<Reply>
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
                write_bytes(ctx, &t.path, &[], IfExists::Fail).await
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

pub(super) fn unlock(ctx: &Ctx, req: &Request, t: &Target) -> Reply {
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
    fn owner_and_timeout() {
        let b = "<D:lockinfo><D:owner><D:href>http://me</D:href></D:owner></D:lockinfo>";
        assert_eq!(owner_text(b), "http://me");
        assert_eq!(owner_text("<D:owner/>"), "");
        assert_eq!(parse_timeout(Some("Second-600")), Duration::from_secs(600));
        assert_eq!(parse_timeout(Some("Infinite, Second-4100000000")), MAX_TIMEOUT);
        assert_eq!(parse_timeout(Some("Second-99999")), MAX_TIMEOUT);
    }
}
