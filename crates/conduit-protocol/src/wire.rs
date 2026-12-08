//! Little-endian cursor helpers with bounds checking.

use crate::error::ProtocolError;

pub(crate) struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], ProtocolError> {
        if self.buf.len() < n {
            return Err(ProtocolError::Truncated);
        }
        let (head, tail) = self.buf.split_at(n);
        self.buf = tail;
        Ok(head)
    }

    pub fn u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.take(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16, ProtocolError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Result<u32, ProtocolError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u64(&mut self) -> Result<u64, ProtocolError> {
        Ok(u64::from_le_bytes(self.array::<8>()?))
    }

    /// `u32` length-prefixed byte string.
    pub fn bytes(&mut self, max: usize) -> Result<&'a [u8], ProtocolError> {
        let len = self.u32()? as usize;
        if len > max {
            return Err(ProtocolError::Malformed("byte string too long"));
        }
        self.take(len)
    }

    pub fn i16(&mut self) -> Result<i16, ProtocolError> {
        Ok(i16::from_le_bytes(self.array::<2>()?))
    }

    pub fn i32(&mut self) -> Result<i32, ProtocolError> {
        Ok(i32::from_le_bytes(self.array::<4>()?))
    }

    pub fn i64(&mut self) -> Result<i64, ProtocolError> {
        Ok(i64::from_le_bytes(self.array::<8>()?))
    }

    /// Strict boolean: only `0` and `1` are accepted.
    pub fn bool(&mut self) -> Result<bool, ProtocolError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ProtocolError::Malformed("invalid bool")),
        }
    }

    /// `u8` presence flag (strict bool) followed by a string when present.
    pub fn opt_string(&mut self, max: usize) -> Result<Option<String>, ProtocolError> {
        if self.bool()? {
            Ok(Some(self.string(max)?))
        } else {
            Ok(None)
        }
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], ProtocolError> {
        let b = self.take(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(b);
        Ok(out)
    }

    /// `u16` length-prefixed UTF-8 string.
    pub fn string(&mut self, max: usize) -> Result<String, ProtocolError> {
        let len = usize::from(self.u16()?);
        if len > max {
            return Err(ProtocolError::Malformed("string too long"));
        }
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| ProtocolError::Malformed("invalid utf-8"))
    }

    pub fn rest(self) -> &'a [u8] {
        self.buf
    }

    /// Bytes not yet consumed.
    pub fn rest_len(&self) -> usize {
        self.buf.len()
    }

    /// Top-level decoders of every message except auth, pairing and bridge streams (R-16): bytes
    /// after the last known field are a newer peer's additions and are ignored, so a phone and a
    /// Mac released separately keep understanding each other.
    pub fn finish_lenient(self) {}

    /// Strict end for auth, pairing and bridge-stream frames: any tail is malformed.
    pub fn finish(self) -> Result<(), ProtocolError> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            Err(ProtocolError::Malformed("trailing bytes"))
        }
    }
}

pub(crate) fn put_bytes(out: &mut Vec<u8>, b: &[u8], max: usize) -> Result<(), ProtocolError> {
    if b.len() > max || b.len() > u32::MAX as usize {
        return Err(ProtocolError::Malformed("byte string too long"));
    }
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
    Ok(())
}

pub(crate) fn put_opt_string(
    out: &mut Vec<u8>,
    s: Option<&str>,
    max: usize,
) -> Result<(), ProtocolError> {
    match s {
        Some(s) => {
            out.push(1);
            put_string(out, s, max)
        }
        None => {
            out.push(0);
            Ok(())
        }
    }
}

pub(crate) fn put_string(out: &mut Vec<u8>, s: &str, max: usize) -> Result<(), ProtocolError> {
    if s.len() > max || s.len() > usize::from(u16::MAX) {
        return Err(ProtocolError::Malformed("string too long"));
    }
    out.extend_from_slice(&(s.len() as u16).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    Ok(())
}
