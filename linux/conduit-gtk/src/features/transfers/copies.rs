//! The copies this computer started, which can be stopped from the Files page and from the transfer
//! panel, and the ones that were: the core lists a stopped copy as failed (the Mac's `FileJobs`).

use super::monitor::{FileState, Row};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// For as long as the core may still list a stopped copy.
const REMEMBERED: Duration = Duration::from_secs(8);

struct Copy {
    id: u64,
    up: bool,
    /// The file that is on its way now (a job may have many).
    current: Rc<dyn Fn() -> String>,
    stop: Rc<dyn Fn()>,
}

#[derive(Default)]
pub struct Copies {
    last: Cell<u64>,
    running: RefCell<Vec<Copy>>,
    /// Name, to the phone, and until when.
    cancelled: RefCell<Vec<(String, bool, Instant)>>,
}

/// Stops one job, with everything that belongs to it.
#[derive(Clone)]
pub struct Stop(Rc<Copies>, u64);

impl Stop {
    pub fn abort(&self) {
        self.0.stop(|c| c.id == self.1);
    }

    /// It is through by itself.
    pub fn ended(&self) {
        self.0.running.borrow_mut().retain(|c| c.id != self.1);
    }
}

impl Copies {
    pub fn begin(self: &Rc<Self>, up: bool, current: impl Fn() -> String + 'static, stop: impl Fn() + 'static) -> Stop {
        let id = self.last.get() + 1;
        self.last.set(id);
        self.running.borrow_mut().push(Copy { id, up, current: Rc::new(current), stop: Rc::new(stop) });
        Stop(Rc::clone(self), id)
    }

    /// Whether the file `name` is being copied by a job that can be stopped. Not while two are at files of
    /// the same name: the core's list does not say which is which.
    pub fn can_cancel(&self, name: &str, up: bool) -> bool {
        self.running.borrow().iter().filter(|c| c.up == up && (c.current)() == name).count() == 1
    }

    /// Stops the job that is copying the file `name` now.
    pub fn cancel(&self, name: &str, up: bool) {
        if self.can_cancel(name, up) {
            self.stop(|c| c.up == up && (c.current)() == name);
        }
    }

    fn stop(&self, which: impl Fn(&Copy) -> bool) {
        let copy = {
            let mut running = self.running.borrow_mut();
            let Some(at) = running.iter().position(which) else { return };
            running.remove(at)
        };
        self.cancelled.borrow_mut().push(((copy.current)(), copy.up, Instant::now() + REMEMBERED));
        (copy.stop)();
    }

    pub fn was_cancelled(&self, name: &str, up: bool) -> bool {
        self.cancelled_at(name, up, Instant::now())
    }

    fn cancelled_at(&self, name: &str, up: bool, now: Instant) -> bool {
        let mut list = self.cancelled.borrow_mut();
        list.retain(|(_, _, until)| *until > now);
        list.iter().any(|(n, u, _)| n == name && *u == up)
    }

    /// `rows` with the failed ones that somebody stopped told apart.
    pub fn told_apart(&self, mut rows: Vec<Row>) -> Vec<Row> {
        for r in rows.iter_mut().filter(|r| r.state == FileState::Failed) {
            if self.was_cancelled(&r.file.name, !r.file.incoming) {
                r.state = FileState::Cancelled;
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::super::monitor::tests::row;
    use super::*;

    fn copy(c: &Rc<Copies>, up: bool, name: &'static str) -> (Stop, Rc<Cell<u32>>) {
        let stopped = Rc::new(Cell::new(0));
        let s = Rc::clone(&stopped);
        (c.begin(up, move || name.to_owned(), move || s.set(s.get() + 1)), stopped)
    }

    #[test]
    fn a_running_copy_is_stopped_once_by_its_file_and_direction() {
        let c = Rc::new(Copies::default());
        let (first, down) = copy(&c, false, "a.mp4");
        let (_, up) = copy(&c, true, "a.mp4");
        assert!(c.can_cancel("a.mp4", true) && c.can_cancel("a.mp4", false) && !c.can_cancel("b.mp4", true));
        c.cancel("a.mp4", true);
        c.cancel("a.mp4", true);
        assert_eq!((up.get(), down.get()), (1, 0));
        assert!(!c.can_cancel("a.mp4", true) && c.can_cancel("a.mp4", false), "no button while it stops");
        first.ended();
        assert!(!c.can_cancel("a.mp4", false));
        c.cancel("a.mp4", false);
        assert_eq!(down.get(), 0, "it had ended by itself");
    }

    #[test]
    fn of_two_files_with_one_name_none_is_stopped_by_name() {
        let c = Rc::new(Copies::default());
        let (first, one) = copy(&c, true, "IMG_1.jpg");
        let (_, two) = copy(&c, true, "IMG_1.jpg");
        assert!(!c.can_cancel("IMG_1.jpg", true));
        c.cancel("IMG_1.jpg", true);
        assert_eq!((one.get(), two.get()), (0, 0));
        first.abort();
        assert!(c.can_cancel("IMG_1.jpg", true));
        c.cancel("IMG_1.jpg", true);
        assert_eq!((one.get(), two.get()), (1, 1));
    }

    #[test]
    fn a_stopped_copy_is_not_a_failed_one_for_a_few_seconds() {
        let c = Rc::new(Copies::default());
        let (stop, stopped) = copy(&c, false, "f1.bin");
        stop.abort();
        stop.abort();
        assert_eq!(stopped.get(), 1);
        let mut sent = row(1, 4, 9, FileState::Failed);
        sent.file.incoming = false;
        let rows = c.told_apart(vec![row(1, 4, 9, FileState::Failed), row(2, 4, 9, FileState::Failed), sent, row(1, 9, 9, FileState::Done)]);
        let states: Vec<FileState> = rows.iter().map(|r| r.state).collect();
        assert_eq!(states, [FileState::Cancelled, FileState::Failed, FileState::Failed, FileState::Done]);
        assert!(!c.cancelled_at("f1.bin", false, Instant::now() + REMEMBERED), "a later failure is one");
    }
}
