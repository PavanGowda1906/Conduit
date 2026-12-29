//! What the transfer panel and Activity say, in the Mac's words ("Mac" reads "this computer").

use super::meter::{highest, left_text, rate_text, RateMeter, Snapshot};
use super::monitor::{Batch, FileState, Monitor, Row};
use crate::features::policy::format_bytes;

fn percent(fraction: f64) -> String {
    format!("{}%", (fraction * 100.0).floor())
}

fn files(n: usize) -> String {
    if n == 1 { "1 file".to_owned() } else { format!("{n} files") }
}

pub fn or_file(name: &str) -> &str {
    if name.is_empty() { "File" } else { name }
}

fn of(done: u64, total: u64) -> String {
    format!("{} of {}", format_bytes(done), format_bytes(total))
}

/// The head of the panel, small or open.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Head {
    pub symbol: &'static str,
    pub failed: bool,
    pub title: String,
    pub title_is_name: bool,
    pub detail: String,
    pub detail_is_name: bool,
    /// "42%", "Done", "Failed"; empty beside a result.
    pub trailing: String,
    pub fraction: f64,
}

/// All that still runs stands still until the phone is back.
fn waits<'a>(running: impl IntoIterator<Item = &'a Snapshot>) -> bool {
    let mut any = false;
    running.into_iter().all(|f| {
        any = true;
        f.waiting
    }) && any
}

const WAITS: &str = "Waiting for the phone…";

/// One line and a thin bar: what is moving, how fast, how long is left.
pub fn pill(m: &Monitor) -> Head {
    let running: Vec<&Snapshot> = m.running().collect();
    let receipt = m.receipt.as_ref().filter(|_| running.is_empty());
    if let Some(r) = receipt {
        return Head {
            symbol: if r.failed() { "error" } else { "check_circle" },
            failed: r.failed(),
            title: r.title().to_owned(),
            detail: r.detail(),
            detail_is_name: r.detail_is_name(),
            fraction: 1.0,
            ..Head::default()
        };
    }
    if running.is_empty() {
        let any = |state| m.rows.iter().any(|r| r.state == state);
        let failed = any(FileState::Failed);
        let (symbol, title, trailing) = if failed {
            ("error", "Transfer failed", "Failed")
        } else if any(FileState::Cancelled) {
            ("close", "Transfer cancelled", "Cancelled")
        } else {
            ("check_circle", "Transfer finished", "Done")
        };
        return Head {
            symbol,
            failed,
            title: title.to_owned(),
            detail: files(m.rows.len()),
            trailing: trailing.to_owned(),
            fraction: 1.0,
            ..Head::default()
        };
    }
    let (done, total) = running.iter().fold((0, 0), |(d, t), f| (d + f.done, t + f.total));
    let waits = waits(m.running());
    let fraction = if total == 0 { f64::from(u8::from(!waits)) } else { (done as f64 / total as f64).min(1.0) };
    let speed = m.meter.current_speed();
    Head {
        symbol: "sync_alt",
        title: if let [one] = running[..] { or_file(&one.name).to_owned() } else { files(running.len()) },
        title_is_name: running.len() == 1,
        detail: if waits {
            WAITS.to_owned()
        } else if speed > 1.0 {
            let left: u64 = running.iter().map(|f| f.left()).sum();
            format!("{} · {}", rate_text(speed), left_text(left as f64 / speed))
        } else {
            "Starting".to_owned()
        },
        trailing: percent(fraction),
        fraction,
        ..Head::default()
    }
}

/// The head of the open panel, above the graph and the files.
pub fn open_head(m: &Monitor) -> Head {
    let small = pill(m);
    let running: Vec<&Snapshot> = m.running().collect();
    let receipt = m.receipt.as_ref().filter(|_| running.is_empty());
    let title = match (receipt, running.len()) {
        (Some(r), _) => r.title().to_owned(),
        // As on the Mac, a file that failed says so itself; what the user stopped is not finished.
        (None, 0) if !small.failed => small.title.clone(),
        (None, 0) => "Transfer finished".to_owned(),
        (None, n) => format!("Transferring {}", files(n)),
    };
    let detail = if let Some(r) = receipt.filter(|r| !r.detail_is_name()) {
        r.detail()
    } else if running.is_empty() {
        let peak = highest(&m.meter.smooth_series());
        if peak > 1.0 { format!("Peak {}", rate_text(peak)) } else { files(m.rows.len()) }
    } else if waits(m.running()) {
        WAITS.to_owned()
    } else {
        let (done, total) = running.iter().fold((0, 0), |(d, t), f| (d + f.done, t + f.total));
        format!("{} · {}", rate_text(m.meter.current_speed()), of(done, total))
    };
    // As on the Mac, only a share that brought nothing is an error here; each file says its own.
    let failed = receipt.is_some_and(|r| r.failed());
    let symbol = if running.is_empty() && small.failed && !failed { "check_circle" } else { small.symbol };
    Head { symbol, failed, title, title_is_name: false, detail, detail_is_name: false, ..small }
}

pub fn has_graph(m: &Monitor) -> bool {
    m.running().next().is_some() || highest(&m.meter.smooth_series()) > 1.0
}

pub fn row_trailing(r: &Row) -> String {
    match r.state {
        FileState::Done => "Done".to_owned(),
        FileState::Failed => "Failed".to_owned(),
        FileState::Cancelled => "Cancelled".to_owned(),
        FileState::Running => percent(r.file.fraction()),
    }
}

pub fn row_caption(r: &Row, meter: &RateMeter) -> String {
    let way = if r.file.incoming { "To this computer" } else { "To phone" };
    let mut parts = vec![way.to_owned(), of(r.file.done, r.file.total)];
    if r.state == FileState::Running && r.file.waiting {
        parts.push("waiting for the phone".to_owned());
    } else if r.state == FileState::Running {
        parts.extend(meter.speed(r.file.id).map(rate_text));
        parts.extend(meter.seconds_left(&r.file).map(left_text));
    }
    parts.join(" · ")
}

/// An Activity entry's one line.
pub struct Line {
    pub symbol: &'static str,
    pub title: String,
    pub detail: String,
    pub failed: bool,
}

pub fn line(b: &Batch) -> Line {
    let n = b.files.len();
    let what = if n == 1 { "File".to_owned() } else { files(n) };
    let cancelled = b.was_cancelled();
    let failed = b.failed();
    let way = |a: &'static str, i: &'static str, both: &'static str| {
        if b.all_in() { a } else if b.all_out() { i } else { both }
    };
    let title = if b.is_running() && waits(b.files.iter().filter(|f| f.state == FileState::Running).map(|f| &f.file)) {
        "Waiting for the phone".to_owned()
    } else if b.is_running() {
        format!("{} {}", way("Receiving", "Sending", "Moving"), what.to_lowercase())
    } else if failed {
        "Transfer failed".to_owned()
    } else if cancelled {
        "Transfer cancelled".to_owned()
    } else {
        format!("{what} {}", way("to this computer", "to phone", "moved"))
    };
    let mut detail = b.files.iter().take(2).map(|f| f.file.name.as_str()).collect::<Vec<_>>().join(", ");
    if n > 2 {
        detail.push_str(&format!(" +{}", n - 2));
    }
    if detail.is_empty() {
        detail = b.receipt.as_ref().map(|r| r.detail()).unwrap_or_default();
    }
    if b.total() > 0 {
        detail.push_str(&format!(" · {}", format_bytes(b.total())));
    }
    let symbol = if failed { "error" } else if cancelled { "close" } else { way("arrow_downward", "arrow_upward", "swap_vert") };
    Line { symbol, title, detail, failed }
}

/// "12 MB of 12 MB · peak 38 MB/s · 4 s · Downloads/Conduit".
pub fn summary(b: &Batch) -> String {
    let mut parts = vec![of(b.done(), b.total())];
    if b.peak > 1.0 {
        parts.push(format!("peak {}", rate_text(b.peak)));
    }
    if let Some(end) = b.ended_ms {
        let s = (((end - b.started_ms) as f64 / 1000.0).round() as i64).max(1);
        parts.push(if s < 60 { format!("{s} s") } else { format!("{} min {} s", s / 60, s % 60) });
    }
    if b.receipt.as_ref().is_some_and(|r| !r.failed()) {
        parts.push("Downloads/Conduit".to_owned());
    }
    parts.join(" · ")
}

pub fn file_status(r: &Row) -> String {
    match r.state {
        FileState::Done => format_bytes(r.file.total),
        FileState::Failed => "Failed".to_owned(),
        FileState::Cancelled => "Cancelled".to_owned(),
        FileState::Running if r.file.waiting => "Waiting".to_owned(),
        FileState::Running => percent(r.file.fraction()),
    }
}

/// Files too small to measure a speed get no flat graph.
pub fn batch_has_graph(b: &Batch) -> bool {
    b.series.len() >= 2 && b.peak > 1.0
}

/// Changes when an entry has to be built anew, not on every step of its progress.
pub fn shape(b: &Batch) -> String {
    let files = b.receipt.as_ref().map(|r| (r.files.len(), r.failure.is_some()));
    format!("{}-{}-{}-{}-{}-{files:?}", b.files.len(), b.is_running(), batch_has_graph(b), b.failed_count(), b.was_cancelled())
}

#[cfg(test)]
mod tests {
    use super::super::monitor::tests::{receipt, row, List};
    use super::*;
    use FileState::{Cancelled, Done, Failed, Running};

    fn seen(looks: &[Vec<Row>]) -> Monitor {
        let mut m = Monitor::default();
        for (i, l) in looks.iter().enumerate() {
            m.apply(l.clone(), i as f64, i as i64, &List::default());
        }
        m
    }

    #[test]
    fn the_small_panel_says_what_moves_how_fast_and_how_long() {
        let mb = 1_000_000;
        let m = seen(&[vec![row(1, 0, 10 * mb, Running)]]);
        let h = pill(&m);
        assert_eq!((h.title.as_str(), h.detail.as_str(), h.trailing.as_str()), ("f1.bin", "Starting", "0%"));
        assert!(h.title_is_name && h.symbol == "sync_alt");
        let m = seen(&[vec![row(1, 0, 10 * mb, Running)], vec![row(1, 2 * mb, 10 * mb, Running)]]);
        assert_eq!((pill(&m).detail.as_str(), pill(&m).trailing.as_str()), ("2.0 MB/s · 4 s left", "20%"));
        let two = seen(&[vec![row(1, 1, 4, Running), row(2, 0, 4, Running), row(3, 9, 9, Done)]]);
        assert_eq!((pill(&two).title.as_str(), pill(&two).trailing.as_str()), ("2 files", "12%"));
    }

    #[test]
    fn a_copy_that_waits_for_the_phone_says_so_and_has_not_failed() {
        let still = |id, done, total| {
            let mut r = row(id, done, total, Running);
            r.file.waiting = true;
            r
        };
        let mb = 1_000_000;
        let m = seen(&[vec![row(1, 0, 10 * mb, Running)], vec![still(1, 2 * mb, 10 * mb)]]);
        let h = pill(&m);
        assert_eq!((h.detail.as_str(), h.trailing.as_str(), h.symbol, h.failed), ("Waiting for the phone…", "20%", "sync_alt", false));
        assert_eq!(open_head(&m).detail, "Waiting for the phone…");
        assert_eq!(row_caption(&m.rows[0], &m.meter), "To this computer · 2.0 MB of 10 MB · waiting for the phone");
        assert_eq!(file_status(&m.rows[0]), "Waiting");
        // The phone had not even said how large it is.
        assert_eq!(pill(&seen(&[vec![still(1, 0, 0)]])).trailing, "0%");
        // Another one moves.
        let m = seen(&[vec![still(1, 0, 4), row(2, 1, 4, Running)]]);
        assert_eq!(pill(&m).detail, "Starting");
    }

    #[test]
    fn the_small_panel_says_how_it_ended() {
        let say = |m: &Monitor| {
            let h = pill(m);
            (h.title, h.detail, h.trailing, h.symbol, h.failed)
        };
        let done = say(&seen(&[vec![row(1, 4, 4, Done)]]));
        assert_eq!(done, ("Transfer finished".into(), "1 file".into(), "Done".into(), "check_circle", false));
        let bad = say(&seen(&[vec![row(1, 4, 4, Done), row(2, 1, 4, Failed)]]));
        assert_eq!(bad, ("Transfer failed".into(), "2 files".into(), "Failed".into(), "error", true));
        let stopped = seen(&[vec![row(1, 4, 4, Done), row(2, 1, 4, Cancelled)]]);
        assert_eq!(say(&stopped), ("Transfer cancelled".into(), "2 files".into(), "Cancelled".into(), "close", false));
        assert_eq!((open_head(&stopped).title.as_str(), open_head(&stopped).symbol), ("Transfer cancelled", "close"));
        let both = seen(&[vec![row(1, 1, 4, Failed), row(2, 1, 4, Cancelled)]]);
        assert_eq!((pill(&both).title.as_str(), open_head(&both).title.as_str()), ("Transfer failed", "Transfer finished"));
        let mut m = seen(&[vec![row(1, 4, 4, Done)]]);
        m.show_receipt(receipt(&["/d/a.txt"], 1, None), &List::default());
        assert_eq!(say(&m), ("Saved to Downloads/Conduit".into(), "a.txt".into(), "".into(), "check_circle", false));
        assert!(pill(&m).detail_is_name);
        // Another file is on its way: that comes first.
        m.apply(vec![row(2, 0, 4, Running)], 9.0, 9, &List::default());
        assert_eq!(pill(&m).title, "f2.bin");
    }

    #[test]
    fn the_open_panel_adds_sizes_and_the_peak() {
        let mb = 1_000_000;
        let m = seen(&[vec![row(1, 0, 10 * mb, Running)], vec![row(1, 2 * mb, 10 * mb, Running)]]);
        let h = open_head(&m);
        assert_eq!((h.title.as_str(), h.detail.as_str()), ("Transferring 1 file", "2.0 MB/s · 2.0 MB of 10 MB"));
        assert!(has_graph(&m));
        assert_eq!(row_caption(&m.rows[0], &m.meter), "To this computer · 2.0 MB of 10 MB · 2.0 MB/s · 4 s left");
        assert_eq!(row_trailing(&m.rows[0]), "20%");
        let mut m = seen(&[vec![row(1, 0, mb, Running)], vec![row(1, mb, mb, Done)]]);
        assert_eq!((open_head(&m).title.as_str(), open_head(&m).detail.as_str()), ("Transfer finished", "Peak 1.0 MB/s"));
        assert_eq!(row_caption(&m.rows[0], &m.meter), "To this computer · 1.0 MB of 1.0 MB");
        m.show_receipt(receipt(&["/d/a", "/d/b"], 3, Some("No space")), &List::default());
        assert_eq!(open_head(&m).title, "Partly saved to Downloads/Conduit");
        assert_eq!(open_head(&m).detail, "2 of 3 saved. No space");
        assert!(!has_graph(&seen(&[vec![row(1, 1, 1, Done)]])));
    }

    fn batch(files: Vec<Row>, ended: bool) -> Batch {
        Batch { files, started_ms: 1_000, ended_ms: ended.then_some(66_400), ..Batch::default() }
    }

    fn out(mut r: Row) -> Row {
        r.file.incoming = false;
        r
    }

    #[test]
    fn a_line_in_activity_says_what_moved_and_where() {
        let say = |b: &Batch| {
            let l = line(b);
            (l.title, l.detail, l.symbol)
        };
        let (a, b, c) = (row(1, 5, 1_500, Done), row(2, 5, 1_500, Done), row(3, 5, 1_000, Done));
        let one = batch(vec![a.clone()], true);
        assert_eq!(say(&one), ("File to this computer".into(), "f1.bin · 1.5 KB".into(), "arrow_downward"));
        let three = batch(vec![a.clone(), b.clone(), c.clone()], false);
        assert_eq!(say(&three), ("Receiving 3 files".into(), "f1.bin, f2.bin +1 · 4.0 KB".into(), "arrow_downward"));
        assert_eq!(say(&batch(vec![out(a.clone())], false)).0, "Sending file");
        assert_eq!(say(&batch(vec![out(a.clone()), out(b.clone())], true)).0, "2 files to phone");
        assert_eq!(say(&batch(vec![out(a.clone()), b.clone()], true)), ("2 files moved".into(), "f1.bin, f2.bin · 3.0 KB".into(), "swap_vert"));
        assert_eq!(say(&batch(vec![row(1, 0, 0, Failed)], true)), ("Transfer failed".into(), "f1.bin".into(), "error"));
        let stopped = batch(vec![row(1, 1, 1_500, Cancelled)], true);
        assert_eq!(say(&stopped), ("Transfer cancelled".into(), "f1.bin · 1.5 KB".into(), "close"));
        assert!(!line(&stopped).failed);
        assert!(line(&batch(vec![row(1, 1, 1_500, Cancelled), row(2, 0, 0, Failed)], true)).failed);
        assert_eq!(say(&batch(vec![row(1, 1, 1_500, Cancelled), b.clone()], true)).0, "2 files to this computer");
        let mut none = batch(vec![], true);
        none.receipt = Some(receipt(&[], 2, Some("The link dropped")));
        assert_eq!(say(&none), ("Transfer failed".into(), "The link dropped".into(), "error"));
    }

    #[test]
    fn the_summary_and_each_file() {
        let mut b = batch(vec![row(1, 5, 1_500, Done), row(2, 750, 1_500, Failed)], true);
        assert_eq!(summary(&b), "2.2 KB of 3.0 KB · 1 min 5 s");
        b.peak = 2_000_000.0;
        b.ended_ms = Some(1_100);
        b.receipt = Some(receipt(&["/d/a"], 2, Some("x")));
        assert_eq!(summary(&b), "2.2 KB of 3.0 KB · peak 2.0 MB/s · 1 s · Downloads/Conduit");
        let s: Vec<String> = [row(1, 0, 1_500, Done), row(2, 1, 3, Failed), row(3, 1, 3, Running), row(4, 1, 3, Cancelled)].iter().map(file_status).collect();
        assert_eq!(s, ["1.5 KB", "Failed", "33%", "Cancelled"]);
    }

    #[test]
    fn progress_alone_does_not_build_an_entry_anew() {
        let a = batch(vec![row(1, 5, 1_500, Running)], false);
        let mut b = batch(vec![row(1, 900, 1_500, Running)], false);
        assert_eq!(shape(&a), shape(&b));
        b.series = vec![1.0, 9.0];
        b.peak = 9.0;
        assert_ne!(shape(&a), shape(&b));
        assert_ne!(shape(&a), shape(&batch(vec![row(1, 5, 1_500, Done)], true)));
    }
}
