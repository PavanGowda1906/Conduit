//! PROPFIND and its XML.

use super::*;

/// Href for a virtual path under the server's prefix.
pub(super) fn href(prefix: &str, path: &str) -> String {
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

pub(super) fn active_lock(l: &Lock, prefix: &str) -> String {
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

pub(super) async fn propfind<R, W>(ctx: &Ctx, req: &Request, t: &Target, body: &mut Body, r: &mut R, w: &mut W) -> io::Result<Reply>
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
