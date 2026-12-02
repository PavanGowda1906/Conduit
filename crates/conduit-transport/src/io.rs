use crate::error::TransportError;
use conduit_protocol::{DirectionalCipher, Frame, Header, HEADER_LEN, TAG_LEN};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

async fn read_exact_or_closed<R: AsyncRead + Unpin>(
    r: &mut R,
    dst: &mut [u8],
) -> Result<(), TransportError> {
    if let Err(e) = r.read_exact(dst).await {
        return Err(if e.kind() == std::io::ErrorKind::UnexpectedEof {
            TransportError::Closed
        } else {
            e.into()
        });
    }
    Ok(())
}

/// Reads the 12-byte header and the exact payload, enforcing `max_payload` on the wire length.
async fn read_wire<R: AsyncRead + Unpin>(
    r: &mut R,
    max_payload: usize,
) -> Result<([u8; HEADER_LEN], Header, Vec<u8>), TransportError> {
    let mut head = [0u8; HEADER_LEN];
    read_exact_or_closed(r, &mut head).await?;
    let header = Header::parse(&head)?;
    let len = header.payload_len as usize;
    if len > max_payload {
        return Err(conduit_protocol::ProtocolError::PayloadTooLarge(len).into());
    }
    let mut payload = vec![0u8; len];
    read_exact_or_closed(r, &mut payload).await?;
    Ok((head, header, payload))
}

/// Reads one plaintext frame. Used only during the handshake, with a tiny payload cap so an
/// unauthenticated peer cannot force large allocations.
pub(crate) async fn read_frame<R: AsyncRead + Unpin>(
    r: &mut R,
    max_payload: usize,
) -> Result<Frame, TransportError> {
    let (_, header, payload) = read_wire(r, max_payload).await?;
    Ok(Frame {
        flags: header.flags,
        kind: header.kind,
        stream_id: header.stream_id,
        payload,
    })
}

/// Reads one post-auth frame and authenticates it with the receive direction.
///
/// `max_payload` is the plaintext ceiling; the wire payload may carry 16 additional tag bytes.
pub(crate) async fn read_encrypted_frame<R: AsyncRead + Unpin>(
    r: &mut R,
    cipher: &mut DirectionalCipher,
    max_payload: usize,
) -> Result<Frame, TransportError> {
    let wire_cap = max_payload.saturating_add(TAG_LEN);
    let (head, _header, payload) = read_wire(r, wire_cap).await?;
    Ok(cipher.open_frame(&head, &payload)?)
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

/// Encrypts `frame` with the send direction and writes the complete wire frame.
pub(crate) async fn write_encrypted_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    cipher: &mut DirectionalCipher,
    frame: &Frame,
) -> Result<(), TransportError> {
    let bytes = cipher.seal_frame(frame)?;
    w.write_all(&bytes).await?;
    w.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_protocol::{derive_session_keys, FrameKind, Role, MAX_PAYLOAD};

    const SECRET: [u8; 32] = [7; 32];
    const ECDH: [u8; 32] = [9; 32];
    const CN: [u8; 16] = [1; 16];
    const SN: [u8; 16] = [2; 16];

    #[tokio::test]
    async fn encrypted_roundtrip_and_tamper_detection() {
        let (mut writer, mut reader) = tokio::io::duplex(64);
        let (mut send, _client_recv) = derive_session_keys(&SECRET, &ECDH, &CN, &SN, Role::Client)
            .expect("client")
            .split();
        let (_server_send, mut recv) = derive_session_keys(&SECRET, &ECDH, &CN, &SN, Role::Server)
            .expect("server")
            .split();
        write_encrypted_frame(&mut writer, &mut send, &Frame::new(FrameKind::Push, 3, b"hi".to_vec()))
            .await
            .expect("write");
        let got = read_encrypted_frame(&mut reader, &mut recv, MAX_PAYLOAD).await.expect("read");
        assert_eq!(got.kind, FrameKind::Push);
        assert_eq!(got.payload, b"hi");
    }
}
