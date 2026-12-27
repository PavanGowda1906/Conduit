//! A long-running helper whose output is handled line by line (port of Helpers/LineProcess.swift).
//! Closing its input is how it is asked to end; that also happens when this app dies. Its output is never
//! logged or kept.

use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};

use crate::output::LineScanner;

/// How long it may take to end after its input closed.
const GRACE: Duration = Duration::from_secs(3);

/// Dropping it closes the helper's input too.
#[derive(Debug)]
pub struct LineProcess {
    open: Option<oneshot::Sender<()>>,
}

impl LineProcess {
    pub fn close(&mut self) {
        self.open.take();
    }
}

/// Follows `child`, which has its input and output piped. The channel ends once it has exited and its
/// last line was sent. Call it inside a tokio runtime.
pub fn follow(child: Child) -> (LineProcess, mpsc::UnboundedReceiver<String>) {
    follow_for(child, GRACE)
}

fn follow_for(mut child: Child, grace: Duration) -> (LineProcess, mpsc::UnboundedReceiver<String>) {
    let (open, closed) = oneshot::channel::<()>();
    let (tx, rx) = mpsc::unbounded_channel();
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    tokio::spawn(async move {
        let read = async {
            let Some(mut out) = stdout else { return };
            let (mut scanner, mut chunk) = (LineScanner::new(), [0u8; 1024]);
            while let Ok(n @ 1..) = out.read(&mut chunk).await {
                for line in scanner.feed(&chunk[..n]) {
                    let _ = tx.send(line);
                }
            }
        };
        let live = async {
            // Resolves when the handle is closed or dropped.
            let _ = closed.await;
            drop(stdin);
            tokio::time::sleep(grace).await;
        };
        let wait = async {
            tokio::select! {
                _ = child.wait() => return,
                () = live => {}
            }
            let _ = child.start_kill();
            let _ = child.wait().await;
        };
        // Something it started may still write after it is gone.
        tokio::join!(read, wait);
    });
    (LineProcess { open: Some(open) }, rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::process::Command;

    fn start(program: &str, args: &[&str], grace: Duration) -> (LineProcess, mpsc::UnboundedReceiver<String>) {
        let mut c = Command::new(program);
        c.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        follow_for(c.spawn().unwrap(), grace)
    }

    #[tokio::test]
    async fn lines_arrive_while_it_runs_and_closing_ends_it() {
        let (mut p, mut rx) = start("/bin/sh", &["-c", "echo one; printf two; echo; read x; echo bye"], GRACE);
        assert_eq!((rx.recv().await.as_deref(), rx.recv().await.as_deref()), (Some("one"), Some("two")));
        assert!(rx.try_recv().is_err());
        p.close();
        assert_eq!(rx.recv().await.as_deref(), Some("bye"), "every line arrives before the end");
        assert_eq!(rx.recv().await, None);
    }

    #[tokio::test]
    async fn dropping_it_ends_it_too() {
        let (p, mut rx) = start("/bin/sh", &["-c", "read x; echo bye"], GRACE);
        drop(p);
        assert_eq!((rx.recv().await.as_deref(), rx.recv().await), (Some("bye"), None));
    }

    #[tokio::test]
    async fn one_that_ignores_its_input_is_stopped() {
        let begun = std::time::Instant::now();
        let (mut p, mut rx) = start("/bin/sleep", &["60"], Duration::from_millis(200));
        p.close();
        p.close();
        assert_eq!(rx.recv().await, None);
        assert!(begun.elapsed() < Duration::from_secs(20));
    }

    // The tool itself is gone, but something it started still writes: the end waits for that too.
    #[tokio::test]
    async fn the_end_comes_after_the_last_line() {
        let (_p, mut rx) = start("/bin/sh", &["-c", "echo one; (sleep 0.3; echo late) & exit 0"], GRACE);
        let mut seen = Vec::new();
        while let Some(l) = rx.recv().await {
            seen.push(l);
        }
        assert_eq!(seen, ["one", "late"]);
    }

    // A copy of its input in another child would keep it open after `close`, or after this app is gone.
    #[tokio::test]
    async fn other_children_do_not_keep_its_input_open() {
        let begun = std::time::Instant::now();
        let (mut p, mut rx) = start("/bin/sh", &["-c", "echo up; read x"], Duration::from_secs(30));
        assert_eq!(rx.recv().await.as_deref(), Some("up"));
        let mut sibling = Command::new("/bin/sleep").arg("20").kill_on_drop(true).spawn().unwrap();
        p.close();
        assert_eq!(rx.recv().await, None);
        assert!(begun.elapsed() < Duration::from_secs(15), "the sibling ends after 20");
        let _ = sibling.kill().await;
    }
}
