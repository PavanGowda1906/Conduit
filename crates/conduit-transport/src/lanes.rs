//! Session writer task with two QoS lanes (HANDOFF Task 9).
//!
//! The control loop never writes to the socket itself. It hands frames to a writer task that
//! owns the write half and the send cipher, so a 256 KiB upload chunk crawling over Wi-Fi can
//! never hold up reading responses, answering a phone `PING`, or our own keep-alive.
//!
//! * **Control lane:** `PING` and `PONG` always; any other frame under [`CONTROL_MAX`] bytes
//!   only while no bulk frame is queued (see below).
//! * **Bulk lane:** everything else.
//!
//! The writer always takes a waiting control frame first and writes at most one bulk frame
//! between two looks at the control lane. Frames are sealed when they are written, so the AEAD
//! counter follows wire order whatever the lanes do.
//!
//! Deviation from the plan's "frames < 16 KiB are control": requests may depend on the order
//! they were sent in (a pipelined upload's short last chunk must not overtake the full chunks
//! before it, or the phone answers 416). So a small RPC frame queues behind any bulk frame
//! still waiting, and in effect only `PING` / `PONG`, which carry no ordering, overtake.
//! Small frames still never wait for a bulk queue that is empty.

use crate::error::TransportError;
use crate::io::write_encrypted_frame;
use conduit_protocol::{DirectionalCipher, Frame, FrameKind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// Frames below this many plaintext bytes are control traffic.
pub(crate) const CONTROL_MAX: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lane {
    Control,
    Bulk,
}

/// Picks a lane. `bulk_queued` is the number of bulk frames not yet taken by the writer.
pub(crate) fn lane_for(frame: &Frame, bulk_queued: usize) -> Lane {
    match frame.kind {
        FrameKind::Ping | FrameKind::Pong => Lane::Control,
        _ if frame.payload.len() < CONTROL_MAX && bulk_queued == 0 => Lane::Control,
        _ => Lane::Bulk,
    }
}

/// The control loop's side of the writer. Enqueuing never blocks.
pub(crate) struct Lanes {
    control: mpsc::UnboundedSender<Frame>,
    bulk: mpsc::UnboundedSender<Frame>,
    /// Bulk frames enqueued and not yet taken by the writer (never under the true count).
    bulk_queued: Arc<AtomicUsize>,
}

impl Lanes {
    /// Queues `frame` for the writer. Fails only once the writer has stopped.
    pub(crate) fn send(&self, frame: Frame) -> Result<(), TransportError> {
        match lane_for(&frame, self.bulk_queued.load(Ordering::Acquire)) {
            Lane::Control => self.control.send(frame).map_err(|_| TransportError::Closed),
            Lane::Bulk => {
                self.bulk_queued.fetch_add(1, Ordering::AcqRel);
                self.bulk.send(frame).map_err(|_| {
                    self.bulk_queued.fetch_sub(1, Ordering::AcqRel);
                    TransportError::Closed
                })
            }
        }
    }
}

/// A running writer: its lanes, the first write error it hit, and its task.
pub(crate) struct Writer {
    pub(crate) lanes: Lanes,
    /// Resolves with the error that stopped the writer (a failed or timed-out write).
    pub(crate) failed: oneshot::Receiver<TransportError>,
    pub(crate) task: JoinHandle<()>,
}

/// Spawns the writer. `write_timeout` bounds each frame's write; a peer that stops reading
/// for that long ends the session.
pub(crate) fn spawn_writer<W>(w: W, cipher: DirectionalCipher, write_timeout: Duration) -> Writer
where
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (control, control_rx) = mpsc::unbounded_channel();
    let (bulk, bulk_rx) = mpsc::unbounded_channel();
    let bulk_queued = Arc::new(AtomicUsize::new(0));
    let (failed_tx, failed) = oneshot::channel();
    let task = tokio::spawn(run_writer(
        w,
        cipher,
        control_rx,
        bulk_rx,
        Arc::clone(&bulk_queued),
        write_timeout,
        failed_tx,
    ));
    Writer { lanes: Lanes { control, bulk, bulk_queued }, failed, task }
}

async fn run_writer<W: AsyncWrite + Unpin>(
    mut w: W,
    mut cipher: DirectionalCipher,
    mut control: mpsc::UnboundedReceiver<Frame>,
    mut bulk: mpsc::UnboundedReceiver<Frame>,
    bulk_queued: Arc<AtomicUsize>,
    write_timeout: Duration,
    failed: oneshot::Sender<TransportError>,
) {
    loop {
        // `biased`: a waiting control frame always goes first, and the loop comes back here
        // after every single bulk frame.
        let frame = tokio::select! {
            biased;
            Some(f) = control.recv() => f,
            Some(f) = bulk.recv() => {
                bulk_queued.fetch_sub(1, Ordering::AcqRel);
                f
            }
            else => break,
        };
        let res = tokio::time::timeout(write_timeout, write_encrypted_frame(&mut w, &mut cipher, frame)).await;
        let err = match res {
            Ok(Ok(())) => continue,
            Ok(Err(e)) => e,
            Err(_) => TransportError::Timeout,
        };
        let _ = failed.send(err);
        return;
    }
    let _ = w.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::read_encrypted_frame;
    use conduit_protocol::{derive_session_keys, Role, MAX_PAYLOAD};
    use tokio::io::DuplexStream;

    fn ciphers() -> (DirectionalCipher, DirectionalCipher) {
        let (send, _) = derive_session_keys(&[7; 32], &[9; 32], &[1; 16], &[2; 16], Role::Client).expect("c").split();
        let (_, recv) = derive_session_keys(&[7; 32], &[9; 32], &[1; 16], &[2; 16], Role::Server).expect("s").split();
        (send, recv)
    }

    fn req(id: u32, len: usize) -> Frame {
        Frame::new(FrameKind::RpcRequest, id, vec![id as u8; len])
    }

    async fn read_n(r: &mut DuplexStream, recv: &mut DirectionalCipher, n: usize) -> Vec<(FrameKind, u32)> {
        let mut out = Vec::new();
        for _ in 0..n {
            let f = read_encrypted_frame(r, recv, MAX_PAYLOAD).await.expect("frame");
            out.push((f.kind, f.stream_id));
        }
        out
    }

    #[test]
    fn lane_rules() {
        assert_eq!(lane_for(&Frame::ping(1), 5), Lane::Control);
        assert_eq!(lane_for(&Frame::pong(1), 5), Lane::Control);
        assert_eq!(lane_for(&req(1, 100), 0), Lane::Control);
        assert_eq!(lane_for(&req(1, CONTROL_MAX - 1), 0), Lane::Control);
        assert_eq!(lane_for(&req(1, CONTROL_MAX), 0), Lane::Bulk);
        // A small request never overtakes a queued bulk frame.
        assert_eq!(lane_for(&req(1, 100), 1), Lane::Bulk);
    }

    /// Pings queued behind four 256 KiB chunks go out after at most one of them, and the
    /// chunks (and a short tail chunk) keep their order.
    #[tokio::test]
    async fn control_frames_jump_queued_bulk_frames_but_bulk_keeps_its_order() {
        // A pipe much smaller than one chunk: the writer is stuck in chunk 1 when the pings land.
        let (w, mut r) = tokio::io::duplex(4096);
        let (send, mut recv) = ciphers();
        let writer = spawn_writer(w, send, Duration::from_secs(5));
        for id in 1..=4 {
            writer.lanes.send(req(id, 256 * 1024)).expect("bulk");
        }
        // The short tail chunk waits behind the full ones (bulk is not empty).
        writer.lanes.send(req(5, 100)).expect("tail");
        tokio::task::yield_now().await;
        writer.lanes.send(Frame::ping(100)).expect("ping");
        writer.lanes.send(Frame::pong(101)).expect("pong");
        let order = read_n(&mut r, &mut recv, 7).await;
        let pos = |k: FrameKind, id: u32| order.iter().position(|e| *e == (k, id)).expect("present");
        assert!(pos(FrameKind::Ping, 100) <= 1, "ping waited behind more than one bulk frame: {order:?}");
        assert!(pos(FrameKind::Pong, 101) <= 2, "pong waited behind more than one bulk frame: {order:?}");
        let reqs: Vec<u32> = order.iter().filter(|e| e.0 == FrameKind::RpcRequest).map(|e| e.1).collect();
        assert_eq!(reqs, vec![1, 2, 3, 4, 5], "bulk order and the tail chunk's place are kept");
        drop(writer.lanes);
        writer.task.await.expect("writer ends when the lanes close");
    }

    /// Without bulk traffic, small frames simply go out in the order they were sent.
    #[tokio::test]
    async fn small_frames_keep_fifo_order() {
        let (w, mut r) = tokio::io::duplex(1 << 16);
        let (send, mut recv) = ciphers();
        let writer = spawn_writer(w, send, Duration::from_secs(5));
        for id in 1..=20 {
            writer.lanes.send(req(id, 10)).expect("send");
        }
        let order = read_n(&mut r, &mut recv, 20).await;
        assert_eq!(order.iter().map(|e| e.1).collect::<Vec<_>>(), (1..=20).collect::<Vec<_>>());
    }

    /// A peer that stops reading ends the writer with `Timeout`; later sends fail fast.
    #[tokio::test]
    async fn a_stalled_peer_fails_the_writer() {
        let (w, _r) = tokio::io::duplex(64);
        let (send, _) = ciphers();
        let writer = spawn_writer(w, send, Duration::from_millis(100));
        writer.lanes.send(req(1, 4096)).expect("send");
        let err = tokio::time::timeout(Duration::from_secs(5), writer.failed).await.expect("reported").expect("err");
        assert_eq!(err, TransportError::Timeout);
        writer.task.await.expect("stopped");
        assert_eq!(writer.lanes.send(Frame::ping(1)), Err(TransportError::Closed));
    }
}
