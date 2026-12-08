//! MOVE and COPY.

use super::*;

/// Uploads in-memory bytes to the phone through a staged write.
pub(super) async fn write_bytes(ctx: &Ctx, path: &str, data: &[u8], overwrite: IfExists) -> Result<(), VfsError> {
    let staged = StagedWrite::open(Arc::clone(&ctx.vfs), path, data.len() as u64, overwrite).await?;
    let sent = staged.write_all(data).await;
    staged.finish(sent).await.map(drop)
}

/// `overwrite` replaces an existing destination file in the phone's atomic staged commit.
async fn copy_file(ctx: &Ctx, src: &FileEntry, dest: &str, overwrite: IfExists) -> Result<(), VfsError> {
    let staged = StagedWrite::open(Arc::clone(&ctx.vfs), dest, src.size, overwrite).await?;
    let id = staged.id();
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
    staged.finish(result).await.map(drop)
}

fn copy_tree<'a>(
    ctx: &'a Ctx,
    src: FileEntry,
    dest: String,
    deep: bool,
    overwrite: IfExists,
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
                // F-47: both paths come from the listed folder and a plain name, never from the
                // phone's `path` field or a name with separators.
                let mut entry = child.clone();
                entry.path = child_path(&src.path, &child.name)?;
                let d = child_path(&dest, &child.name)?;
                copy_tree(ctx, entry, d, true, IfExists::Fail, budget).await?;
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
    /// itself ([`IfExists::Replace`]), never deleted ahead of it: if the rename or staged write
    /// then fails, the old file survives.
    replace: IfExists,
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
    let replace = IfExists::from(dest_is_dir == Some(false) && !src_is_dir && !dest_meta);
    if existed && !replace.replaces() {
        // Directories (and in-memory metadata) cannot be replaced in one step.
        let removed = if dest_meta {
            ctx.meta.delete(&dest.path);
            Ok(())
        } else {
            ctx.vfs.delete(&dest.path, Depth::Recursive).await
        };
        removed.map_err(|e| status_of(&e))?;
        ctx.locks.forget(&dest.path);
    }
    Ok(Prepared { dest, existed, replace })
}

pub(super) async fn move_(ctx: &Ctx, req: &Request, src: &Target) -> Reply {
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
                let _ = ctx.meta.delete(&src.path);
            }
            r
        }
    };
    match result {
        Ok(()) => {
            ctx.locks.forget(&src.path);
            if replace.replaces() {
                ctx.locks.forget(&dest.path);
            }
            simple(if existed { 204 } else { 201 })
        }
        Err(VfsError::NotFound) => simple(409),
        Err(e) => simple(status_of(&e)),
    }
}

pub(super) async fn copy(ctx: &Ctx, req: &Request, src: &Target) -> Reply {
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
            if replace.replaces() {
                ctx.locks.forget(&dest.path);
            }
            simple(if existed { 204 } else { 201 })
        }
        Err(VfsError::NotFound) => simple(409),
        Err(e) => simple(status_of(&e)),
    }
}
