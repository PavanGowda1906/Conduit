//! A link that is gone for a moment does not end a batch of copies: what it broke is tried again once the phone is
//! back. Port of `PhoneFileCopier.patiently` in the Mac app.

use conduit_ffi::{ConduitClient, ConduitError, ConnState, TransferDirection};
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// Files in a row that the link or a full disk stopped before a batch gives up. A file's own fault never counts.
const MAX_FAILURES: usize = 3;
/// How often one file is begun. The link may break each time because of it.
const MAX_TRIES: usize = 5;

/// Whose fault it is that a file did not get through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The link broke, or the phone did not answer in time.
    Link,
    /// There is no space left.
    Full,
    /// This file's own; the next one may be fine.
    File,
}

pub(crate) trait Cause {
    fn fault(&self) -> Fault;
}

impl Cause for ConduitError {
    fn fault(&self) -> Fault {
        match self {
            // Without an answer in time the link is as good as gone: Conduit notices that a little later.
            ConduitError::NotConnected | ConduitError::Timeout => Fault::Link,
            ConduitError::StorageFull | ConduitError::Remote { status: 507 } => Fault::Full,
            _ => Fault::File,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    Up,
    Away,
    /// Another phone is in use now, or this one was unpaired: it will not come back.
    Gone,
}

/// Tells the list of transfers about one file: `None` that it waits for the phone, else whether it arrived.
type Tell = Arc<dyn Fn(TransferDirection, &str, Option<bool>) + Send + Sync>;

/// The row of a file that waits. However the copy ends, also cancelled in the middle of it, the row does not stay.
struct Waits<'a> {
    tell: &'a Tell,
    way: TransferDirection,
    name: &'a str,
    /// Its row was told to wait.
    told: bool,
    arrived: bool,
}

impl Waits<'_> {
    fn begin(&mut self) {
        self.told = true;
        (self.tell)(self.way, self.name, None);
    }
}

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        if self.told {
            (self.tell)(self.way, self.name, Some(self.arrived));
        }
    }
}

/// For one batch.
pub(crate) struct Patience {
    link: Box<dyn Fn() -> Link + Send + Sync>,
    tell: Tell,
    /// Told when a wait begins and ends.
    waiting: Box<dyn Fn(bool) + Send + Sync>,
    /// Between two looks, and before every repeat.
    pause: Duration,
    limit: Duration,
    /// Waited in vain. Until something works again, nothing more is waited for.
    gave_up: bool,
    streak: usize,
}

impl Patience {
    pub(crate) fn new(client: &Arc<ConduitClient>, waiting: impl Fn(bool) + Send + Sync + 'static) -> Patience {
        let c = Arc::clone(client);
        let link = move || match c.session().state {
            _ if c.is_shut_down() => Link::Gone,
            ConnState::Active => Link::Up,
            _ => Link::Away,
        };
        let c = Arc::clone(client);
        let tell = move |way, name: &str, end: Option<bool>| match end {
            None => c.vfs_transfer_waits(way, name.to_owned()),
            Some(arrived) => c.vfs_transfer_settled(way, name.to_owned(), arrived),
        };
        Patience {
            link: Box::new(link),
            tell: Arc::new(tell),
            waiting: Box::new(waiting),
            pause: Duration::from_secs(1),
            limit: Duration::from_secs(60),
            gave_up: false,
            streak: 0,
        }
    }

    /// Runs one step, and again when the link broke in it, once the phone is back. `run` hears whether it is a repeat.
    pub(crate) async fn step<T, E: Cause, F: Future<Output = Result<T, E>>>(&mut self, run: impl Fn(bool) -> F) -> Result<T, E> {
        self.tries(run, None).await
    }

    /// The same for one file, whose row in the list of transfers waits as well instead of having failed.
    pub(crate) async fn copy<T, E: Cause, F: Future<Output = Result<T, E>>>(
        &mut self,
        way: TransferDirection,
        name: &str,
        run: impl Fn(bool) -> F,
    ) -> Result<T, E> {
        let tell = Arc::clone(&self.tell);
        self.tries(run, Some(Waits { tell: &tell, way, name, told: false, arrived: false })).await
    }

    async fn tries<T, E: Cause, F: Future<Output = Result<T, E>>>(&mut self, run: impl Fn(bool) -> F, mut row: Option<Waits<'_>>) -> Result<T, E> {
        let mut tries = 0;
        loop {
            let e = match run(tries > 0).await {
                Ok(v) => {
                    (self.gave_up, self.streak) = (false, 0);
                    if let Some(r) = &mut row {
                        r.arrived = true;
                    }
                    return Ok(v);
                }
                Err(e) => e,
            };
            tries += 1;
            if e.fault() == Fault::Link && tries < MAX_TRIES && self.waited(row.as_mut()).await {
                continue;
            }
            if e.fault() != Fault::File {
                self.streak += 1;
            }
            return Err(e);
        }
    }

    /// The rest of the batch can't get through either.
    pub(crate) fn is_over(&self) -> bool {
        self.gave_up || self.streak >= MAX_FAILURES
    }

    /// Whether the phone came back in time. Always pauses first: a link that says it is up and breaks at once must not be
    /// tried without end.
    async fn waited(&mut self, row: Option<&mut Waits<'_>>) -> bool {
        if self.gave_up {
            return false;
        }
        if let Some(r) = row {
            r.begin();
        }
        (self.waiting)(true);
        let end = Instant::now() + self.limit;
        let is_back = loop {
            tokio::time::sleep(self.pause).await;
            match (self.link)() {
                Link::Up => break true,
                Link::Away if Instant::now() < end => {}
                _ => break false,
            }
        };
        (self.waiting)(false);
        self.gave_up = !is_back;
        is_back
    }
}

/// After a repeat met a file of its own name: the first try had arrived, and only the phone's answer was lost.
pub(crate) async fn had_arrived(c: &ConduitClient, local: &Path, remote: &str) -> bool {
    let here = tokio::fs::metadata(local).await.ok().map(|m| m.len());
    here.is_some() && c.vfs_stat(remote.to_owned()).await.ok().map(|f| f.size) == here
}

/// For a batch whose phone does not come back.
#[cfg(test)]
pub(crate) fn in_vain() -> Patience {
    tests::patience(&[Link::Gone])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A link that says `states` one after the other, the last one for good.
    pub(super) fn patience(states: &'static [Link]) -> Patience {
        let at = AtomicUsize::new(0);
        Patience {
            link: Box::new(move || states[at.fetch_add(1, Ordering::Relaxed).min(states.len() - 1)]),
            tell: Arc::new(|_, _, _| {}),
            waiting: Box::new(|_| {}),
            pause: Duration::from_millis(1),
            limit: Duration::from_millis(40),
            gave_up: false,
            streak: 0,
        }
    }

    /// Runs one step that fails with `errors` first; how it ended, and how often it was begun.
    fn run(p: &mut Patience, errors: Vec<ConduitError>) -> (bool, usize) {
        let (left, begun) = (Cell::new(errors), Cell::new(0));
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("runtime");
        let r = rt.block_on(p.step(|again| {
            assert_eq!(again, begun.get() > 0);
            begun.set(begun.get() + 1);
            let mut all = left.take();
            let e = if all.is_empty() { None } else { Some(all.remove(0)) };
            left.set(all);
            async { e.map_or(Ok(()), Err) }
        }));
        (r.is_ok(), begun.get())
    }

    fn gone() -> ConduitError {
        ConduitError::NotConnected
    }

    #[test]
    fn a_short_break_costs_nothing() {
        let mut p = patience(&[Link::Away, Link::Away, Link::Up]);
        assert_eq!(run(&mut p, vec![gone()]), (true, 2));
        assert_eq!(run(&mut p, vec![ConduitError::Timeout, gone()]), (true, 3));
        assert!(!p.is_over());
    }

    #[test]
    fn the_row_of_a_file_waits_as_long_as_the_copy_does() {
        use std::sync::Mutex;
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("runtime");
        let to = TransferDirection::ToMac;
        let told = |states: &'static [Link], breaks: usize, limit: Duration| {
            let said: Arc<Mutex<Vec<(String, Option<bool>)>>> = Arc::default();
            let mut p = patience(states);
            let s = Arc::clone(&said);
            p.tell = Arc::new(move |_, name, end| s.lock().expect("lock").push((name.to_owned(), end)));
            let begun = Cell::new(0);
            let copy = p.copy(to, "a", |_| {
                begun.set(begun.get() + 1);
                let r = if begun.get() > breaks { Ok(()) } else { Err(gone()) };
                async { r }
            });
            let _ = rt.block_on(async { tokio::time::timeout(limit, copy).await });
            let said = said.lock().expect("lock").clone();
            said.into_iter().map(|(n, end)| (n == "a").then_some(end)).collect::<Option<Vec<_>>>().expect("its name")
        };
        let long = Duration::from_secs(9);
        assert_eq!(told(&[Link::Up], 0, long), [], "nothing broke");
        assert_eq!(told(&[Link::Away, Link::Up], 1, long), [None, Some(true)]);
        assert_eq!(told(&[Link::Up], 2, long), [None, None, Some(true)]);
        assert_eq!(told(&[Link::Gone], 9, long), [None, Some(false)]);
        // Cancelled in the middle of the wait.
        assert_eq!(told(&[Link::Away], 9, Duration::from_millis(5)), [None, Some(false)]);
    }

    #[test]
    fn a_phone_that_stays_away_ends_it() {
        for mut p in [patience(&[Link::Away]), in_vain()] {
            assert_eq!(run(&mut p, vec![gone(), gone()]), (false, 1));
            assert!(p.is_over());
            assert_eq!(run(&mut p, vec![gone(), gone()]), (false, 1), "not waited for twice");
            assert_eq!(run(&mut p, vec![]), (true, 1));
            assert!(!p.is_over(), "it works again");
        }
    }

    #[test]
    fn one_file_that_breaks_the_link_is_left_out() {
        let mut p = patience(&[Link::Up]);
        assert_eq!(run(&mut p, (0..9).map(|_| gone()).collect()), (false, MAX_TRIES));
        assert!(!p.is_over());
    }

    #[test]
    fn only_a_full_disk_counts_not_the_files() {
        let mut p = patience(&[Link::Up]);
        for _ in 0..9 {
            assert_eq!(run(&mut p, vec![ConduitError::Conflict]), (false, 1));
        }
        assert!(!p.is_over());
        for _ in 0..MAX_FAILURES {
            assert!(!p.is_over());
            assert_eq!(run(&mut p, vec![ConduitError::StorageFull]), (false, 1));
        }
        assert!(p.is_over());
    }
}
