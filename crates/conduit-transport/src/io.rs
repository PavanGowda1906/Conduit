use crate::error::TransportError;
use conduit_protocol::{Frame, Header, HEADER_LEN};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Reads one frame, rejecting payloads larger than `max_payload`
/// (pre-auth reads use a tiny cap so unauthenticated peers cannot force allocations).
pub(crate) async fn read_frame<R: AsyncRead + Unpin>(
    r: &mut R,
    max_payload: usize,
) -> Result<Frame, TransportError> {
    let mut head = [0u8; HEADER_LEN];
    match r.read_exact(&mut head).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(TransportError::Closed)
        }
        Err(e) => return Err(e.into()),
    }
    let header = Header::parse(&head)?;
    let len = header.payload_len as usize;
    if len > max_payload {
        return Err(conduit_protocol::ProtocolError::PayloadTooLarge(len).into());
    }
    let mut payload = vec![0u8; len];
    if let Err(e) = r.read_exact(&mut payload).await {
        return Err(if e.kind() == std::io::ErrorKind::UnexpectedEof {
            TransportError::Closed
        } else {
            e.into()
        });
    }
    Ok(Frame {
        flags: header.flags,
        kind: header.kind,
        stream_id: header.stream_id,
        payload,
    })
}

pub(crate) async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    frame: &Frame,
) -> Result<(), TransportError> {
    let bytes = frame.encode()?;
    w.write_all(&bytes).await?;
    w.flush().await?;
    Ok(())
}
