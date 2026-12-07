//! In-memory WebDAV write locks (exclusive only; shared requests are granted as exclusive).

use conduit_vfs::path::is_within;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::Instant;

pub const MAX_TIMEOUT: Duration = Duration::from_secs(3600);
const MAX_LOCKS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lock {
    pub token: String,
    pub root: String,
    pub infinite: bool,
    pub owner: String,
    pub timeout: Duration,
    expires: Instant,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LockError {
    /// Another lock covers the resource.
    Locked,
    /// Unknown or expired token.
    NoSuchLock,
    TooMany,
    Random,
}

#[derive(Default)]
pub struct LockTable {
    locks: Mutex<HashMap<String, Lock>>,
}

fn new_token() -> Result<String, LockError> {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).map_err(|_| LockError::Random)?;
    b[6] = (b[6] & 0x0F) | 0x40; // UUID v4
    b[8] = (b[8] & 0x3F) | 0x80;
    let h: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "opaquelocktoken:{}-{}-{}-{}-{}",
        h[0..4].concat(),
        h[4..6].concat(),
        h[6..8].concat(),
        h[8..10].concat(),
        h[10..16].concat()
    ))
}

/// Tokens (`<...>` contents) mentioned in an `If` or `Lock-Token` header.
pub fn tokens_in(header: &str) -> Vec<&str> {
    header
        .split('<')
        .skip(1)
        .filter_map(|s| s.split_once('>').map(|(t, _)| t.trim()))
        .filter(|t| t.starts_with("opaquelocktoken:"))
        .collect()
}

pub(crate) fn covers(lock: &Lock, path: &str) -> bool {
    lock.root == path || (lock.infinite && is_within(path, &lock.root))
}

impl LockTable {
    fn with<T>(&self, f: impl FnOnce(&mut HashMap<String, Lock>) -> T) -> T {
        let mut g = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        g.retain(|_, l| l.expires > now);
        f(&mut g)
    }

    pub fn lock(&self, root: &str, infinite: bool, owner: &str, timeout: Duration) -> Result<Lock, LockError> {
        let timeout = timeout.min(MAX_TIMEOUT);
        let token = new_token()?;
        self.with(|m| {
            let conflict = m.values().any(|l| covers(l, root) || (infinite && is_within(&l.root, root)));
            if conflict {
                return Err(LockError::Locked);
            }
            if m.len() >= MAX_LOCKS {
                return Err(LockError::TooMany);
            }
            let lock = Lock {
                token: token.clone(),
                root: root.to_owned(),
                infinite,
                owner: owner.to_owned(),
                timeout,
                expires: Instant::now() + timeout,
            };
            m.insert(token, lock.clone());
            Ok(lock)
        })
    }

    pub fn refresh(&self, token: &str, timeout: Duration) -> Result<Lock, LockError> {
        let timeout = timeout.min(MAX_TIMEOUT);
        self.with(|m| {
            let l = m.get_mut(token).ok_or(LockError::NoSuchLock)?;
            l.timeout = timeout;
            l.expires = Instant::now() + timeout;
            Ok(l.clone())
        })
    }

    /// Removes `token` if its lock covers `path`.
    pub fn unlock(&self, token: &str, path: &str) -> Result<(), LockError> {
        self.with(|m| match m.get(token) {
            Some(l) if covers(l, path) => {
                m.remove(token);
                Ok(())
            }
            _ => Err(LockError::NoSuchLock),
        })
    }

    /// Whether a request with header `if_header` may modify `path` (and, for `deep`, everything
    /// below it): every covering lock's token must be presented.
    pub fn may_modify(&self, path: &str, deep: bool, if_header: Option<&str>) -> bool {
        let presented = if_header.map(tokens_in).unwrap_or_default();
        self.with(|m| {
            m.values()
                .filter(|l| covers(l, path) || (deep && is_within(&l.root, path)))
                .all(|l| presented.contains(&l.token.as_str()))
        })
    }

    /// Every live lock, for answering many paths with one table sweep.
    pub fn snapshot(&self) -> Vec<Lock> {
        self.with(|m| m.values().cloned().collect())
    }

    /// Drops locks on or below `path` (after it was deleted or moved).
    pub fn forget(&self, path: &str) {
        self.with(|m| m.retain(|_, l| !is_within(&l.root, path)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn lock_lifecycle() {
        let t = LockTable::default();
        let l = t.lock("/a", true, "me", Duration::from_secs(60)).expect("lock");
        assert!(l.token.starts_with("opaquelocktoken:") && l.token.len() == 16 + 36);
        assert_eq!(t.lock("/a/b", false, "x", Duration::from_secs(5)), Err(LockError::Locked));
        assert_eq!(t.lock("/", true, "x", Duration::from_secs(5)), Err(LockError::Locked));
        assert!(t.lock("/other", false, "x", Duration::from_secs(5)).is_ok());

        assert!(!t.may_modify("/a/b", false, None));
        let hdr = format!("(<{}>)", l.token);
        assert!(t.may_modify("/a/b", false, Some(&hdr)));
        assert!(!t.may_modify("/", true, Some(&hdr)), "deep op also hits /other");

        assert_eq!(t.unlock(&l.token, "/zzz"), Err(LockError::NoSuchLock));
        t.unlock(&l.token, "/a").expect("unlock");
        assert!(t.may_modify("/a/b", false, None));

        let short = t.lock("/s", false, "", Duration::from_secs(10)).expect("lock");
        tokio::time::advance(Duration::from_secs(11)).await;
        assert_eq!(t.refresh(&short.token, Duration::from_secs(10)), Err(LockError::NoSuchLock), "expired");
        assert!(t.lock("/s", false, "", Duration::from_secs(10)).is_ok());
    }

    #[test]
    fn parses_tokens() {
        assert_eq!(tokens_in("(<opaquelocktoken:abc>) (Not <urn:x>)"), ["opaquelocktoken:abc"]);
        assert_eq!(tokens_in("<opaquelocktoken:1>"), ["opaquelocktoken:1"]);
        assert!(tokens_in("").is_empty());
    }
}
