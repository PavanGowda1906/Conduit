package com.conduit.companion

import java.math.BigInteger
import java.security.AlgorithmParameters
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.PrivateKey
import java.security.interfaces.ECPrivateKey
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPrivateKeySpec
import java.security.spec.X509EncodedKeySpec
import javax.crypto.KeyAgreement

/**
 * Standard JCA P-256 (`secp256r1`) ephemeral ECDH helpers using the fixed 26-byte X.509 SPKI
 * header for uncompressed 65-byte SEC1 points (`0x04 || X[32] || Y[32]`). Zero external dependencies.
 */
object EcdhP256 {
    const val PUB_KEY_LEN = 65
    const val SHARED_SECRET_LEN = 32

    private val P = BigInteger(
        "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff",
        16,
    )
    private val A = P.subtract(BigInteger.valueOf(3))
    private val B = BigInteger(
        "5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b",
        16,
    )

    /** Fixed 26-byte X.509 SubjectPublicKeyInfo prefix for P-256 uncompressed 65-byte points. */
    internal val SPKI_PREFIX = byteArrayOf(
        0x30, 0x59,
        0x30, 0x13,
        0x06, 0x07, 0x2a, 0x86.toByte(), 0x48, 0xce.toByte(), 0x3d, 0x02, 0x01,
        0x06, 0x08, 0x2a, 0x86.toByte(), 0x48, 0xce.toByte(), 0x3d, 0x03, 0x01, 0x07,
        0x03, 0x42, 0x00,
    )

    class KeyPair internal constructor(
        val privateKey: PrivateKey,
        val publicBytes: ByteArray,
    ) {
        fun destroy() {
            runCatching { privateKey.destroy() }
        }
    }

    fun generateKeyPair(): KeyPair {
        val kpg = KeyPairGenerator.getInstance("EC")
        kpg.initialize(ECGenParameterSpec("secp256r1"))
        val kp = kpg.generateKeyPair()
        val ecPub = kp.public as? ECPublicKey ?: throw ProtocolException("not an EC public key")
        val pubBytes = encodeUncompressed(ecPub)
        return KeyPair(kp.private, pubBytes)
    }

    internal fun encodeUncompressed(pub: ECPublicKey): ByteArray {
        val out = ByteArray(PUB_KEY_LEN)
        out[0] = 0x04
        writeCoord32(pub.w.affineX, out, 1)
        writeCoord32(pub.w.affineY, out, 33)
        return out
    }

    private fun writeCoord32(coord: BigInteger, dst: ByteArray, offset: Int) {
        if (coord.signum() < 0 || coord >= P) throw ProtocolException("coordinate out of range")
        val raw = coord.toByteArray()
        when {
            raw.size == 32 -> System.arraycopy(raw, 0, dst, offset, 32)
            raw.size == 33 && raw[0] == 0.toByte() -> System.arraycopy(raw, 1, dst, offset, 32)
            raw.size < 32 -> System.arraycopy(raw, 0, dst, offset + (32 - raw.size), raw.size)
            else -> throw ProtocolException("bad coordinate size")
        }
    }

    /**
     * Validates that [bytes] is a 65-byte uncompressed SEC1 point on `secp256r1` (not identity,
     * prefix `0x04`, coordinates in `[0, p)`, satisfies `y^2 == x^3 - 3x + b mod p`), and decodes
     * it via standard JCA X.509 SPKI.
     */
    fun validateAndDecodePublicKey(bytes: ByteArray): ECPublicKey {
        if (bytes.size != PUB_KEY_LEN || bytes[0] != 0x04.toByte()) {
            throw ProtocolException("P-256 public key must be 65-byte uncompressed SEC1")
        }
        val x = BigInteger(1, bytes.copyOfRange(1, 33))
        val y = BigInteger(1, bytes.copyOfRange(33, 65))
        if (x >= P || y >= P) {
            throw ProtocolException("P-256 coordinate out of field range")
        }
        val lhs = y.multiply(y).mod(P)
        val rhs = x.pow(3).add(A.multiply(x)).add(B).mod(P)
        if (lhs != rhs) {
            throw ProtocolException("P-256 point is not on curve")
        }
        return try {
            val spki = SPKI_PREFIX + bytes
            KeyFactory.getInstance("EC").generatePublic(X509EncodedKeySpec(spki)) as ECPublicKey
        } catch (_: GeneralSecurityException) {
            throw ProtocolException("invalid P-256 SPKI public key")
        }
    }

    /** Computes the 32-byte ECDH shared secret; caller must zeroize the returned array. */
    fun agree(privateKey: PrivateKey, peerPublicBytes: ByteArray): ByteArray {
        val peerPub = validateAndDecodePublicKey(peerPublicBytes)
        return try {
            val ka = KeyAgreement.getInstance("ECDH")
            ka.init(privateKey)
            ka.doPhase(peerPub, true)
            val secret = ka.generateSecret()
            if (secret.size != SHARED_SECRET_LEN) {
                throw ProtocolException("unexpected ECDH shared secret size ${secret.size}")
            }
            secret
        } catch (e: ProtocolException) {
            throw e
        } catch (_: GeneralSecurityException) {
            throw ProtocolException("ECDH key agreement failed")
        }
    }

    /** Deterministic private key loader used by cross-platform golden vector tests. */
    internal fun privateKeyFromScalar(scalarBytes: ByteArray): ECPrivateKey {
        require(scalarBytes.size == 32) { "scalar must be 32 bytes" }
        val params = AlgorithmParameters.getInstance("EC").apply {
            init(ECGenParameterSpec("secp256r1"))
        }
        val ecSpec = params.getParameterSpec(ECParameterSpec::class.java)
        val spec = ECPrivateKeySpec(BigInteger(1, scalarBytes), ecSpec)
        return KeyFactory.getInstance("EC").generatePrivate(spec) as ECPrivateKey
    }
}
