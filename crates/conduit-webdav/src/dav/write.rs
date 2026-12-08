//! PUT, MKCOL and DELETE.

use super::*;

pub(super) async fn put<R, W>(ctx: &Ctx, req: &Request, t: &Target, body: &mut Body, r: &mut R, w: &mut W) -> io::Result<Reply>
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
    // A dropped connection drops this future, and with it the staged write, which aborts.
    let staged = match StagedWrite::open(Arc::clone(&ctx.vfs), &t.path, expected, IfExists::Replace).await {
        Ok(s) => s,
        Err(VfsError::NotFound) => return Ok(simple(409)), // parent collection missing
        Err(e) => return Ok(simple(status_of(&e))),
    };
    body.begin(w).await?;
    Ok(match put_body(&*ctx.vfs, staged.id(), body, r).await {
        Ok(()) => match staged.commit().await {
            Ok(_) => simple(if existed { 204 } else { 201 }),
            Err(e) => simple(status_of(&e)),
        },
        Err(e) => {
            staged.abort().await;
            match e {
                PutError::Body => Reply::Streamed { keep: false },
                PutError::Vfs(e) => simple(status_of(&e)),
            }
        }
    })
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

pub(super) async fn mkcol<R, W>(ctx: &Ctx, req: &Request, t: &Target, body: &mut Body, r: &mut R, w: &mut W) -> io::Result<Reply>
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

pub(super) async fn delete(ctx: &Ctx, req: &Request, t: &Target) -> Reply {
    if is_protected(&t.raw) || t.path == "/" {
        return simple(403);
    }
    if is_macos_metadata_path(&t.path) {
        return simple(if ctx.meta.delete(&t.path) { 204 } else { 404 });
    }
    if !ctx.locks.may_modify(&t.path, true, if_header(req)) {
        return simple(423);
    }
    match ctx.vfs.delete(&t.path, Depth::Recursive).await {
        Ok(()) => {
            let _ = ctx.meta.delete(&t.path);
            ctx.locks.forget(&t.path);
            simple(204)
        }
        Err(e) => simple(status_of(&e)),
    }
}
