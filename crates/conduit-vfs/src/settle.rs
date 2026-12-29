//! Files that are still being written on the phone. A camera saves a quick picture first and writes the finished one
//! over it a moment later (Portrait, Night): whoever asks for it at once would meet both.

use crate::backend::VfsBackend;
use crate::error::VfsError;
use crate::picture::is_whole;
use conduit_protocol::vfs::MAX_CHUNK;
use conduit_protocol::ProtocolError;
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;

/// Rests before each further try, 5 s in all. Longer than the 2 s for which an old size may be remembered.
const RESTS_MS: [u64; 4] = [300, 700, 1500, 2500];

/// Runs `attempt` again while its file changes under it.
pub async fn settled<T, F, Fut>(mut attempt: F) -> Result<T, VfsError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, VfsError>>,
{
    let mut result = attempt().await;
    for (n, rest) in RESTS_MS.into_iter().enumerate() {
        match &result {
            // The last: fewer bytes than the phone had promised.
            Err(VfsError::Conflict | VfsError::RangeNotSatisfiable | VfsError::Protocol(ProtocolError::Truncated)) => {}
            // It was there a moment ago: replaced, not deleted.
            Err(VfsError::NotFound) if n > 0 => {}
            _ => break,
        }
        tokio::time::sleep(Duration::from_millis(rest)).await;
        result = attempt().await;
    }
    result
}

/// The whole file, or `None` when it is larger than `limit`. A file that changes meanwhile is read again; `before` is
/// the size it had a moment ago. A picture that never gets whole is given as it is.
pub async fn read_file(backend: &dyn VfsBackend, path: &str, before: u64, limit: u64) -> Result<Option<Vec<u8>>, VfsError> {
    let part = Mutex::new(None);
    let result = settled(|| async {
        let Some(bytes) = read_once(backend, path, limit).await? else { return Ok(None) };
        if (bytes.is_empty() && before > 0) || !is_whole(&bytes) {
            *part.lock().unwrap_or_else(|e| e.into_inner()) = Some(bytes);
            return Err(VfsError::Conflict);
        }
        Ok(Some(bytes))
    })
    .await;
    match (result, part.into_inner().unwrap_or_else(|e| e.into_inner())) {
        (Err(VfsError::Conflict), Some(bytes)) => Ok(Some(bytes)),
        (result, _) => result,
    }
}

async fn read_once(backend: &dyn VfsBackend, path: &str, limit: u64) -> Result<Option<Vec<u8>>, VfsError> {
    let mut out = Vec::new();
    let mut size = None;
    loop {
        let chunk = backend.read(path, out.len() as u64, MAX_CHUNK as u32).await?;
        if chunk.total_size > limit {
            return Ok(None);
        }
        if *size.get_or_insert(chunk.total_size) != chunk.total_size {
            return Err(VfsError::Conflict);
        }
        if chunk.data.is_empty() && !chunk.eof {
            return Err(VfsError::Protocol(ProtocolError::Truncated));
        }
        out.extend_from_slice(&chunk.data);
        if chunk.eof {
            return Ok(Some(out));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryVfs;
    use std::cell::Cell;

    async fn tries(answers: &[Result<u8, VfsError>]) -> (usize, Result<u8, VfsError>) {
        let n = Cell::new(0);
        let result = settled(|| {
            let answer = answers.get(n.get()).or(answers.last()).cloned().unwrap_or(Ok(0));
            n.set(n.get() + 1);
            async move { answer }
        })
        .await;
        (n.get(), result)
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_that_changes_is_read_until_it_is_finished() {
        let (n, result) = tries(&[Err(VfsError::RangeNotSatisfiable), Err(VfsError::NotFound), Err(VfsError::Protocol(ProtocolError::Truncated)), Ok(7)]).await;
        assert!(matches!((n, result), (4, Ok(7))));
        let (n, result) = tries(&[Err(VfsError::Conflict)]).await;
        assert!(matches!((n, result), (5, Err(VfsError::Conflict))), "not for ever");
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_else_is_tried_again() {
        for error in [VfsError::NotFound, VfsError::Forbidden, VfsError::Unavailable, VfsError::Timeout] {
            let (n, result) = tries(&[Err(error), Ok(1)]).await;
            assert!(matches!((n, result), (1, Err(_))));
        }
    }

    #[tokio::test]
    async fn the_whole_file_or_none_of_it() {
        let phone = MemoryVfs::new();
        let photo: Vec<u8> = (0..MAX_CHUNK * 2 + 5).map(|i| i as u8).collect();
        phone.put_file("/DCIM/Camera/a.jpg", &photo).expect("file");
        phone.put_file("/empty", b"").expect("file");
        let size = photo.len() as u64;
        assert!(read_file(&phone, "/DCIM/Camera/a.jpg", size, size).await.expect("read").is_some_and(|b| b == photo));
        assert!(read_file(&phone, "/DCIM/Camera/a.jpg", size, size - 1).await.expect("read").is_none(), "too large");
        assert!(read_file(&phone, "/empty", 0, 10).await.expect("read").is_some_and(|b| b.is_empty()));
        assert!(matches!(read_file(&phone, "/gone", 1, 10).await, Err(VfsError::NotFound)));
    }

    #[tokio::test(start_paused = true)]
    async fn half_of_a_photo_is_not_taken_for_the_whole() {
        let (half, whole) = (&b"\xFF\xD8\xFF\xDA\0\x02abc"[..], &b"\xFF\xD8\xFF\xDA\0\x02abcdef\xFF\xD9"[..]);
        let phone = MemoryVfs::new();
        phone.put_file("/a.jpg", b"").expect("file");
        let camera = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            phone.put_file("/a.jpg", half).expect("file");
            tokio::time::sleep(Duration::from_millis(2000)).await;
            phone.put_file("/a.jpg", whole).expect("file");
        };
        let (got, ()) = tokio::join!(read_file(&phone, "/a.jpg", 15, 100), camera);
        assert_eq!(got.expect("read").as_deref(), Some(whole));
        phone.put_file("/broken.jpg", half).expect("file");
        assert_eq!(read_file(&phone, "/broken.jpg", 9, 100).await.expect("read").as_deref(), Some(half), "it is all there is");
    }
}
