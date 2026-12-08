//! Per-direction progress timeout for a connection's socket halves (audit F-45).
//!
//! A whole-request deadline would cut legitimate multi-gigabyte GET and PUT bodies, so the timer
//! only runs while a read or write is waiting: it is armed when an operation first returns
//! `Pending` and cleared whenever bytes move. A peer that stops sending (or stops reading) for
//! longer than the limit gets `TimedOut`, which ends the connection and frees its slot.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Instant, Sleep};

pub(crate) struct Stall<T> {
    inner: T,
    limit: Duration,
    timer: Pin<Box<Sleep>>,
    waiting: bool,
}

impl<T> Stall<T> {
    pub(crate) fn new(inner: T, limit: Duration) -> Self {
        Self { inner, limit, timer: Box::pin(tokio::time::sleep(limit)), waiting: false }
    }

    /// Changes the limit for the next wait (a shorter one before the client authenticated).
    pub(crate) fn set_limit(&mut self, limit: Duration) {
        self.limit = limit;
    }

    /// Maps an inner poll result: progress clears the timer, a first `Pending` arms it, and an
    /// expired timer turns the wait into `TimedOut`.
    fn track<R>(&mut self, cx: &mut Context<'_>, res: Poll<io::Result<R>>) -> Poll<io::Result<R>> {
        match res {
            Poll::Ready(r) => {
                self.waiting = false;
                Poll::Ready(r)
            }
            Poll::Pending => {
                if !self.waiting {
                    self.waiting = true;
                    let at = Instant::now() + self.limit;
                    self.timer.as_mut().reset(at);
                }
                match self.timer.as_mut().poll(cx) {
                    Poll::Ready(()) => {
                        self.waiting = false;
                        Poll::Ready(Err(io::Error::new(io::ErrorKind::TimedOut, "peer stalled")))
                    }
                    Poll::Pending => Poll::Pending,
                }
            }
        }
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Stall<T> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let res = Pin::new(&mut this.inner).poll_read(cx, buf);
        this.track(cx, res)
    }
}

impl<T: AsyncBufRead + Unpin> AsyncBufRead for Stall<T> {
    fn poll_fill_buf(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<&[u8]>> {
        let this = self.get_mut();
        // Probe first; on progress ask again for the buffer, which a buffered reader returns at
        // once (the borrow that carries the slice must be the last use of `inner`).
        let probe: Poll<io::Result<()>> = match Pin::new(&mut this.inner).poll_fill_buf(cx) {
            Poll::Ready(Ok(_)) => Poll::Ready(Ok(())),
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Pending => Poll::Pending,
        };
        match this.track(cx, probe) {
            Poll::Ready(Ok(())) => Pin::new(&mut this.inner).poll_fill_buf(cx),
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Pending => Poll::Pending,
        }
    }

    fn consume(self: Pin<&mut Self>, amt: usize) {
        Pin::new(&mut self.get_mut().inner).consume(amt);
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Stall<T> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let this = &mut *self;
        let res = Pin::new(&mut this.inner).poll_write(cx, buf);
        this.track(cx, res)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let res = Pin::new(&mut this.inner).poll_flush(cx);
        this.track(cx, res)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let res = Pin::new(&mut this.inner).poll_shutdown(cx);
        this.track(cx, res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};

    #[tokio::test(start_paused = true)]
    async fn a_silent_peer_times_out_and_a_slow_one_does_not() {
        let (client, server) = tokio::io::duplex(64);
        let mut r = Stall::new(BufReader::new(server), Duration::from_secs(10));
        let (_keep, mut w) = tokio::io::split(client);
        // Bytes every 9 s: never a 10 s stall, however long the whole body takes.
        let writer = tokio::spawn(async move {
            for _ in 0..5 {
                tokio::time::sleep(Duration::from_secs(9)).await;
                w.write_all(b"x").await.expect("write");
            }
            w
        });
        let mut got = [0u8; 5];
        r.read_exact(&mut got).await.expect("slow but moving");
        let _w = writer.await.expect("join");
        // Then silence: the read fails once the limit passes.
        let mut one = [0u8; 1];
        let err = r.read_exact(&mut one).await.expect_err("stalled");
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test(start_paused = true)]
    async fn time_between_operations_does_not_count() {
        let (client, server) = tokio::io::duplex(64);
        let mut r = Stall::new(BufReader::new(server), Duration::from_secs(10));
        let (_keep, mut w) = tokio::io::split(client);
        w.write_all(b"ab").await.expect("write");
        let mut one = [0u8; 1];
        r.read_exact(&mut one).await.expect("first");
        // A long pause with no read pending (the server busy elsewhere) is not a stall.
        tokio::time::sleep(Duration::from_secs(60)).await;
        r.read_exact(&mut one).await.expect("buffered byte");
        assert_eq!(&one, b"b");
    }
}
