//! Shared P-256 (`secp256r1`) ephemeral ECDH helpers and constant-time primitives.

use crate::error::ProtocolError;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

/// Uncompressed SEC1 P-256 point size: `0x04 || X[32] || Y[32]`.
pub const PUB_KEY_LEN: usize = 65;
/// Shared secret X-coordinate length for P-256 ECDH.
pub const SHARED_SECRET_LEN: usize = 32;

/// Ephemeral P-256 keypair whose private key is zeroized on drop.
pub struct EphemeralKeypair {
    secret: SecretKey,
    public_bytes: [u8; PUB_KEY_LEN],
}

impl EphemeralKeypair {
    /// Generates a fresh ephemeral P-256 keypair from the OS CSPRNG.
    pub fn generate() -> Result<Self, ProtocolError> {
        let mut scalar = Zeroizing::new([0u8; 32]);
        loop {
            getrandom::getrandom(scalar.as_mut()).map_err(|_| ProtocolError::Random)?;
            if let Ok(secret) = SecretKey::from_slice(scalar.as_ref()) {
                return Self::from_secret(secret);
            }
        }
    }

    /// Constructs a keypair from a 32-byte big-endian secret scalar (used by deterministic vectors).
    #[cfg(test)]
    pub(crate) fn from_scalar_bytes(bytes: &[u8; 32]) -> Result<Self, ProtocolError> {
        let secret = SecretKey::from_slice(bytes)
            .map_err(|_| ProtocolError::Malformed("invalid P-256 scalar"))?;
        Self::from_secret(secret)
    }

    fn from_secret(secret: SecretKey) -> Result<Self, ProtocolError> {
        let point = secret.public_key().to_encoded_point(false);
        let pub_bytes = <[u8; PUB_KEY_LEN]>::try_from(point.as_bytes())
            .map_err(|_| ProtocolError::Malformed("unexpected P-256 point length"))?;
        if pub_bytes[0] != 0x04 {
            return Err(ProtocolError::Malformed("P-256 point is not uncompressed"));
        }
        Ok(Self { secret, public_bytes: pub_bytes })
    }

    /// 65-byte uncompressed SEC1 public key (`0x04 || X[32] || Y[32]`).
    pub fn public_key_bytes(&self) -> &[u8; PUB_KEY_LEN] {
        &self.public_bytes
    }

    /// Performs P-256 ECDH against a validated 65-byte uncompressed peer public key.
    ///
    /// Callers must zeroize the returned 32-byte shared secret immediately after key derivation.
    pub fn diffie_hellman(&self, peer_pub_bytes: &[u8]) -> Result<[u8; SHARED_SECRET_LEN], ProtocolError> {
        let peer_pk = parse_uncompressed_public_key(peer_pub_bytes)?;
        let scalar = Zeroizing::new(self.secret.to_nonzero_scalar());
        let shared = p256::ecdh::diffie_hellman(*scalar, peer_pk.as_affine());
        let mut out = [0u8; SHARED_SECRET_LEN];
        out.copy_from_slice(shared.raw_secret_bytes());
        Ok(out)
    }
}

/// Validates a 65-byte uncompressed SEC1 P-256 public key (`0x04 || X[32] || Y[32]`),
/// verifying exact length, `0x04` prefix, curve membership, and non-identity.
pub fn parse_uncompressed_public_key(bytes: &[u8]) -> Result<PublicKey, ProtocolError> {
    if bytes.len() != PUB_KEY_LEN {
        return Err(ProtocolError::Malformed("bad P-256 public key length"));
    }
    if bytes[0] != 0x04 {
        return Err(ProtocolError::Malformed("P-256 public key must be uncompressed"));
    }
    PublicKey::from_sec1_bytes(bytes).map_err(|_| ProtocolError::Malformed("invalid P-256 curve point"))
}

/// Validates and copies a 65-byte uncompressed SEC1 P-256 public key.
pub fn validate_public_key_bytes(bytes: &[u8]) -> Result<[u8; PUB_KEY_LEN], ProtocolError> {
    let _ = parse_uncompressed_public_key(bytes)?;
    let mut out = [0u8; PUB_KEY_LEN];
    out.copy_from_slice(bytes);
    Ok(out)
}

/// Constant-time equality for equal-length byte slices.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

/// Lowercase hex encoding helper (never call on secret material in logs).
pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Zeroizes a slice in place.
pub(crate) fn zeroize_bytes(bytes: &mut [u8]) {
    bytes.zeroize();
}
