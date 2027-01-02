//! What the transfer panel and Activity know about running transfers. Port of `TransferMonitor`, `TransferReceipt`
//! (`TransferProgressPanel.swift`) and `TransferActivity` (`ActivityStore.swift`): no timers, no widgets.
//!
//! Names and byte counts only.

use super::meter::{highest, RateMeter, Snapshot};
use conduit_ffi::{ActiveTransferItem, TransferDirection, TransferState};
use std::path::PathBuf;

/// How a phone share ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub files: Vec<PathBuf>,
    pub total: usize,
    pub failure: Option<String>,
    pub can_open: bool,
}

pub fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

impl Receipt {
    pub fn failed(&self) -> bool {
        self.files.is_empty()
    }

    pub fn title(&self) -> &'static str {
        match (self.failed(), &self.failure) {
            (true, _) => "Couldn't receive from phone",
            (false, None) => "Saved to Downloads/Conduit",
            (false, Some(_)) => "Partly saved to Downloads/Conduit",
        }
    }

    pub fn detail(&self) -> String {
        match (self.files.as_slice(), &self.failure) {
            ([], f) => f.clone().unwrap_or_else(|| "Transfer failed".into()),
            (files, Some(f)) => format!("{} of {} saved. {f}", files.len(), self.total),
            ([one], None) => file_name(one),
            (files, None) => format!("{} files", files.len()),
        }
    }

    /// The detail is a file's name (blurred under Privacy Blur).
    pub fn detail_is_name(&self) -> bool {
        self.files.len() == 1 && self.failure.is_none()
    }

    /// Two shares that landed in the same batch: one result for both.
    fn merged(mut self, next: Receipt) -> Receipt {
        self.files.extend(next.files);
        self.total += next.total;
        self.failure = next.failure.or(self.failure);
        self.can_open &= next.can_open;
        self
    }
}

fn join(old: Option<Receipt>, next: Receipt) -> Receipt {
    match old {
        Some(o) => o.merged(next),
        None => next,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    Running,
    Done,
    Failed,
    /// Stopped by the user: not a failure.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub file: Snapshot,
    pub state: FileState,
}

impl Row {
    pub fn of(i: &ActiveTransferItem) -> Row {
        Row {
            file: Snapshot {
                id: i.id,
                name: i.name.clone(),
                incoming: i.direction == TransferDirection::ToMac,
                total: i.total_bytes,
                done: i.done_bytes,
                waiting: i.waiting,
            },
            state: match i.state {
                TransferState::Running => FileState::Running,
                TransferState::Done => FileState::Done,
                TransferState::Failed => FileState::Failed,
            },
        }
    }
}

/// Everything that moved while the panel was up: one entry of Activity.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Batch {
    pub files: Vec<Row>,
    /// Bytes per second of all together, oldest first (the panel's graph, trimmed).
    pub series: Vec<f64>,
    pub peak: f64,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    /// For phone shares: where the files are.
    pub receipt: Option<Receipt>,
}

impl Batch {
    pub fn is_running(&self) -> bool {
        self.ended_ms.is_none()
    }

    pub fn total(&self) -> u64 {
        self.files.iter().map(|f| f.file.total).sum()
    }

    pub fn done(&self) -> u64 {
        self.files.iter().map(|f| if f.state == FileState::Done { f.file.total } else { f.file.done }).sum()
    }

    pub fn failed_count(&self) -> usize {
        self.files.iter().filter(|f| f.state == FileState::Failed).count()
    }

    /// The user stopped everything in it.
    pub fn was_cancelled(&self) -> bool {
        !self.files.is_empty() && self.files.iter().all(|f| f.state == FileState::Cancelled)
    }

    /// Nothing of it arrived, and not only because the user stopped it.
    pub fn failed(&self) -> bool {
        let lost = |f: &Row| matches!(f.state, FileState::Failed | FileState::Cancelled);
        (self.failed_count() > 0 && self.files.iter().all(lost)) || self.receipt.as_ref().is_some_and(Receipt::failed)
    }

    pub fn all_in(&self) -> bool {
        self.files.iter().all(|f| f.file.incoming)
    }

    pub fn all_out(&self) -> bool {
        self.files.iter().all(|f| !f.file.incoming)
    }
}

/// The Activity list.
pub trait Feed {
    fn record(&self, b: Batch) -> u64;
    fn update(&self, id: u64, b: Batch);
}

#[derive(Default)]
pub struct Monitor {
    /// Running first, then the ones that just ended.
    pub rows: Vec<Row>,
    pub meter: RateMeter,
    /// Closed by the user: hidden until this batch has ended.
    dismissed: bool,
    pub receipt: Option<Receipt>,
    batch: Option<(u64, Batch)>,
    /// A share's result that came before its rows were seen: the batch that opens next takes it.
    pending: Option<Receipt>,
}

impl Monitor {
    pub fn running(&self) -> impl Iterator<Item = &Snapshot> + Clone {
        self.rows.iter().filter(|r| r.state == FileState::Running).map(|r| &r.file)
    }

    pub fn is_visible(&self) -> bool {
        (!self.rows.is_empty() || self.receipt.is_some()) && !self.dismissed
    }

    /// One look at the core's list. `false` when nothing was and is there.
    pub fn apply(&mut self, items: Vec<Row>, seconds: f64, now_ms: i64, feed: &dyn Feed) -> bool {
        if items.is_empty() && self.rows.is_empty() {
            return false;
        }
        if self.rows.is_empty() {
            self.meter.reset();
        }
        // Ended ones still count: a file that finished between two looks adds its last bytes.
        let files: Vec<Snapshot> = items.iter().map(|r| r.file.clone()).collect();
        self.meter.record(&files, seconds);
        let (mut rows, ended): (Vec<Row>, Vec<Row>) = items.into_iter().partition(|r| r.state == FileState::Running);
        rows.extend(ended);
        self.rows = rows;
        if self.rows.is_empty() && self.receipt.is_none() {
            self.dismissed = false;
        }
        self.track(now_ms, feed);
        true
    }

    fn track(&mut self, now_ms: i64, feed: &dyn Feed) {
        if self.rows.is_empty() {
            return self.end_batch(now_ms, feed);
        }
        let old = self.batch.take();
        let mut b = match &old {
            Some((_, b)) => b.clone(),
            None => Batch { started_ms: now_ms, receipt: self.pending.take(), ..Batch::default() },
        };
        for row in &self.rows {
            match b.files.iter_mut().find(|f| f.file.id == row.file.id) {
                Some(f) => *f = row.clone(),
                None => b.files.push(row.clone()),
            }
        }
        let smooth = self.meter.smooth_series();
        b.peak = b.peak.max(highest(&smooth));
        b.series = smooth[smooth.len().saturating_sub(60)..].to_vec();
        let id = match old {
            Some((id, before)) => {
                if before != b {
                    feed.update(id, b.clone());
                }
                id
            }
            None => feed.record(b.clone()),
        };
        self.batch = Some((id, b));
    }

    pub fn end_batch(&mut self, now_ms: i64, feed: &dyn Feed) {
        let Some((id, mut b)) = self.batch.take() else { return };
        b.ended_ms = Some(now_ms);
        // Rows that vanished on the way (the phone is another one now) did not make it.
        for f in b.files.iter_mut().filter(|f| f.state == FileState::Running) {
            f.state = FileState::Failed;
        }
        feed.update(id, b);
    }

    /// How a phone share ended. Shown even if the user hid the progress: it is the result. `true` when no batch has
    /// it yet: call [`Self::record_pending`] if none came in a moment.
    pub fn show_receipt(&mut self, r: Receipt, feed: &dyn Feed) -> bool {
        self.receipt = Some(join(self.receipt.take(), r.clone()));
        self.dismissed = false;
        if let Some((id, b)) = &mut self.batch {
            b.receipt = Some(join(b.receipt.take(), r));
            feed.update(*id, b.clone());
            return false;
        }
        self.pending = Some(join(self.pending.take(), r));
        true
    }

    /// No batch took it: an entry of its own.
    pub fn record_pending(&mut self, now_ms: i64, feed: &dyn Feed) {
        let Some(r) = self.pending.take() else { return };
        let file = |(i, p): (usize, &PathBuf)| Row {
            file: Snapshot { id: i as u64, name: file_name(p), incoming: true, ..Snapshot::default() },
            state: FileState::Done,
        };
        let files = r.files.iter().enumerate().map(file).collect();
        let ended_ms = Some(now_ms);
        feed.record(Batch { files, started_ms: now_ms, ended_ms, receipt: Some(r), ..Batch::default() });
    }

    pub fn clear_receipt(&mut self) {
        if self.receipt.take().is_some() && self.rows.is_empty() {
            self.dismissed = false;
        }
    }

    /// The close button: hidden now, and the result is gone.
    pub fn close(&mut self) {
        self.dismissed = true;
        self.clear_receipt();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct List(pub RefCell<Vec<Batch>>);

    impl Feed for List {
        fn record(&self, b: Batch) -> u64 {
            self.0.borrow_mut().push(b);
            self.0.borrow().len() as u64 - 1
        }
        fn update(&self, id: u64, b: Batch) {
            if let Some(old) = self.0.borrow_mut().get_mut(id as usize) {
                *old = b;
            }
        }
    }

    pub fn row(id: u64, done: u64, total: u64, state: FileState) -> Row {
        Row { file: Snapshot { id, name: format!("f{id}.bin"), incoming: true, total, done, waiting: false }, state }
    }

    pub fn receipt(files: &[&str], total: usize, failure: Option<&str>) -> Receipt {
        Receipt {
            files: files.iter().map(PathBuf::from).collect(),
            total,
            failure: failure.map(str::to_owned),
            can_open: true,
        }
    }

    use FileState::{Done, Failed, Running};

    #[test]
    fn a_receipt_says_what_arrived() {
        let say = |r: Receipt| (r.title(), r.detail(), r.failed(), r.detail_is_name());
        let ok = "Saved to Downloads/Conduit";
        assert_eq!(say(receipt(&["/d/a.txt"], 1, None)), (ok, "a.txt".into(), false, true));
        assert_eq!(say(receipt(&["/d/a", "/d/b"], 2, None)), (ok, "2 files".into(), false, false));
        let part = say(receipt(&["/d/a"], 3, Some("The link dropped")));
        assert_eq!(part, ("Partly saved to Downloads/Conduit", "1 of 3 saved. The link dropped".into(), false, false));
        let none = say(receipt(&[], 2, None));
        assert_eq!(none, ("Couldn't receive from phone", "Transfer failed".into(), true, false));
        assert_eq!(receipt(&[], 2, Some("No space")).detail(), "No space");
    }

    #[test]
    fn a_batch_is_one_entry_until_its_last_file_is_gone() {
        let (mut m, feed) = (Monitor::default(), List::default());
        assert!(!m.apply(vec![], 0.0, 0, &feed) && !m.is_visible());
        m.apply(vec![row(1, 0, 100, Running)], 1.0, 1_000, &feed);
        m.apply(vec![row(1, 100, 100, Done), row(2, 50, 200, Running)], 2.0, 2_000, &feed);
        assert_eq!(m.rows.iter().map(|r| r.file.id).collect::<Vec<_>>(), [2, 1], "running first");
        assert!(m.is_visible());
        m.apply(vec![row(2, 200, 200, Done)], 3.0, 3_000, &feed);
        assert!(m.apply(vec![], 4.0, 4_000, &feed) && !m.is_visible());
        let l = feed.0.borrow();
        assert_eq!(l.len(), 1);
        let b = &l[0];
        assert_eq!((b.files.len(), b.started_ms, b.ended_ms, b.failed_count()), (2, 1_000, Some(4_000), 0));
        assert_eq!((b.done(), b.total()), (300, 300));
        assert!(b.peak >= 150.0 && b.series.len() == 2 && b.all_in() && !b.all_out());
    }

    #[test]
    fn what_was_running_when_the_phone_went_away_failed() {
        let (mut m, feed) = (Monitor::default(), List::default());
        m.apply(vec![row(1, 5, 100, Running), row(2, 9, 9, Done)], 1.0, 1, &feed);
        m.apply(vec![], 2.0, 2, &feed);
        let l = feed.0.borrow();
        assert_eq!((l[0].failed_count(), l[0].files[0].state, l[0].done()), (1, Failed, 14));
        drop(l);
        // The next one starts anew.
        m.apply(vec![row(1, 0, 7, Running)], 3.0, 3, &feed);
        assert_eq!(feed.0.borrow().len(), 2);
    }

    #[test]
    fn a_result_belongs_to_the_batch_that_carried_its_files() {
        let (mut m, feed) = (Monitor::default(), List::default());
        m.apply(vec![row(1, 5, 100, Running)], 1.0, 1, &feed);
        assert!(!m.show_receipt(receipt(&["/d/a"], 1, None), &feed));
        assert!(!m.show_receipt(receipt(&["/d/b"], 2, Some("x")), &feed));
        let both = receipt(&["/d/a", "/d/b"], 3, Some("x"));
        assert_eq!(feed.0.borrow()[0].receipt.as_ref(), Some(&both));
        assert_eq!(m.receipt, Some(both));
        m.record_pending(2, &feed);
        assert_eq!(feed.0.borrow().len(), 1);
    }

    #[test]
    fn a_result_before_its_rows_waits_for_them() {
        let (mut m, feed) = (Monitor::default(), List::default());
        assert!(m.show_receipt(receipt(&["/d/a"], 1, None), &feed));
        assert!(m.is_visible() && feed.0.borrow().is_empty());
        m.apply(vec![row(1, 9, 9, Done)], 1.0, 1, &feed);
        m.record_pending(2, &feed);
        assert_eq!(feed.0.borrow().len(), 1);
        assert!(feed.0.borrow()[0].receipt.is_some());
        // None came: it is listed alone.
        m.apply(vec![], 2.0, 3, &feed);
        m.show_receipt(receipt(&["/d/c.txt"], 1, None), &feed);
        m.record_pending(9, &feed);
        let l = feed.0.borrow();
        assert_eq!((l.len(), l[1].files[0].file.name.as_str(), l[1].ended_ms), (2, "c.txt", Some(9)));
    }

    #[test]
    fn a_closed_panel_stays_away_until_the_batch_ends() {
        let (mut m, feed) = (Monitor::default(), List::default());
        m.apply(vec![row(1, 0, 9, Running)], 1.0, 1, &feed);
        m.close();
        m.apply(vec![row(1, 5, 9, Running)], 2.0, 2, &feed);
        assert!(!m.is_visible());
        // The result is shown all the same.
        m.show_receipt(receipt(&["/d/a"], 1, None), &feed);
        assert!(m.is_visible());
        m.close();
        assert!(!m.is_visible() && m.receipt.is_none());
        m.apply(vec![], 3.0, 3, &feed);
        m.apply(vec![row(2, 0, 9, Running)], 4.0, 4, &feed);
        assert!(m.is_visible());
        // A result closed after the batch: the next batch shows.
        m.apply(vec![], 5.0, 5, &feed);
        m.show_receipt(receipt(&["/d/a"], 1, None), &feed);
        m.close();
        m.apply(vec![row(3, 0, 9, Running)], 6.0, 6, &feed);
        assert!(m.is_visible());
    }
}
