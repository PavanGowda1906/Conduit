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
    // Decrypts in the read buffer: the frame's payload is the very allocation `read_wire` made.
    Ok(cipher.open_frame_owned(&head, payload)?)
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
///
/// The payload is sealed in place (`ciphertext || tag` in the frame's own buffer) and written
/// after the header with vectored writes, so the plaintext is never copied.
pub(crate) async fn write_encrypted_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    cipher: &mut DirectionalCipher,
    mut frame: Frame,
) -> Result<(), TransportError> {
    // The tag needs 16 more bytes; reserve them so sealing never reallocates mid-way.
    frame.payload.reserve_exact(TAG_LEN);
    let head = cipher.seal_in_place(&mut frame)?;
    write_all_vectored(w, &head, &frame.payload).await?;
    w.flush().await?;
    Ok(())
}

/// Writes `a` then `b` with as few syscalls as the writer allows (one `writev` for most frames).
async fn write_all_vectored<W: AsyncWrite + Unpin>(w: &mut W, a: &[u8], b: &[u8]) -> std::io::Result<()> {
    let (mut a, mut b) = (a, b);
    while !a.is_empty() {
        let n = w.write_vectored(&[std::io::IoSlice::new(a), std::io::IoSlice::new(b)]).await?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        if n < a.len() {
            a = &a[n..];
        } else {
            b = &b[n - a.len()..];
            a = &[];
        }
    }
    w.write_all(b).await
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
        write_encrypted_frame(&mut writer, &mut send, Frame::new(FrameKind::Push, 3, b"hi".to_vec()))
            .await
            .expect("write");
        let got = read_encrypted_frame(&mut reader, &mut recv, MAX_PAYLOAD).await.expect("read");
        assert_eq!(got.kind, FrameKind::Push);
        assert_eq!(got.payload, b"hi");
    }

    /// Task 8: the vectored in-place writer puts exactly `seal_frame`'s bytes on the wire, even
    /// through a tiny pipe that forces many partial writes.
    #[tokio::test]
    async fn in_place_writer_is_byte_identical_to_seal_frame() {
        let (mut writer, mut reader) = tokio::io::duplex(7);
        let (mut send, _) = derive_session_keys(&SECRET, &ECDH, &CN, &SN, Role::Client).expect("c").split();
        let (mut reference, _) = derive_session_keys(&SECRET, &ECDH, &CN, &SN, Role::Client).expect("c").split();
        let frames: Vec<Frame> = [0usize, 5, 3000]
            .into_iter()
            .map(|n| Frame::new(FrameKind::RpcRequest, n as u32, (0..n).map(|x| x as u8).collect()))
            .collect();
        let mut expected = Vec::new();
        for f in &frames {
            expected.extend(reference.seal_frame(f).expect("seal"));
        }
        let total = expected.len();
        let read = tokio::spawn(async move {
            let mut got = vec![0u8; total];
            tokio::io::AsyncReadExt::read_exact(&mut reader, &mut got).await.expect("read");
            got
        });
        for f in frames {
            write_encrypted_frame(&mut writer, &mut send, f).await.expect("write");
        }
        assert_eq!(read.await.expect("join"), expected);
    }
}

/// Pre-auth frames are tiny (version, nonces, public keys, proofs): the one cap for every
/// client handshake (audit 4.1, defined once).
pub(crate) const HANDSHAKE_MAX_PAYLOAD: usize = 256;

/// Client handshake, first half: `AUTH_HELLO` out, `AUTH_CHALLENGE` in, proof computed but not
/// sent. The USB upgrade holds the proof back because the phone swaps sessions as it accepts it;
/// everyone else passes it straight to [`client_handshake_finish`]. `role: None` sends no role
/// byte (the pre-role transcript every paired phone accepts).
pub(crate) async fn client_handshake_start<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    secret: &[u8],
    role: Option<conduit_protocol::SessionRole>,
) -> Result<(conduit_protocol::ClientHandshake, Frame), TransportError> {
    use conduit_protocol::{new_nonce, ClientHandshake};
    let (mut hs, hello) = match role {
        None => ClientHandshake::start(secret, new_nonce()?)?,
        Some(r) => ClientHandshake::start_with_role(secret, new_nonce()?, r)?,
    };
    write_frame(stream, &hello).await?;
    let challenge = read_frame(stream, HANDSHAKE_MAX_PAYLOAD).await?;
    let proof = hs.on_challenge(&challenge)?;
    Ok((hs, proof))
}

/// Client handshake, second half: sends the proof and turns `AUTH_OK` into the session cipher.
pub(crate) async fn client_handshake_finish<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    hs: conduit_protocol::ClientHandshake,
    proof: &Frame,
) -> Result<conduit_protocol::SessionCipher, TransportError> {
    write_frame(stream, proof).await?;
    let ok = read_frame(stream, HANDSHAKE_MAX_PAYLOAD).await?;
    Ok(hs.on_ok(&ok)?)
}
