package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Test
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Arrays

class AeadSessionTest {
    private val secret = ByteArray(32) { it.toByte() }
    private val ecdh = ByteArray(32) { 0x77 }
    private val cn = ByteArray(16) { 0x11 }
    private val sn = ByteArray(16) { 0x22 }

    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    private fun unhex(s: String): ByteArray {
        require(s.length % 2 == 0) { "odd hex length" }
        return ByteArray(s.length / 2) { i -> s.substring(i * 2, i * 2 + 2).toInt(16).toByte() }
    }

    private fun session(role: AeadRole) = AeadSession.derive(secret, ecdh, cn, sn, role)

    private fun headerOf(wire: ByteArray) = wire.copyOfRange(0, ProtocolCodec.HEADER_LEN)
    private fun payloadOf(wire: ByteArray) = wire.copyOfRange(ProtocolCodec.HEADER_LEN, wire.size)

    private fun open(session: AeadSession, wire: ByteArray) = session.openFrame(headerOf(wire), payloadOf(wire))

    /** Same v3 PFS vector the Rust `aead::tests::golden_v3_vector_matches_android` test checks. */
    @Test
    fun goldenV3VectorMatchesRust() {
        val raw = unhex(File("../../crates/conduit-protocol/testdata/pfs_v3_session.hex").readText().trim())
        val key = raw.copyOfRange(0, 32)
        val clientNonce = raw.copyOfRange(32, 48)
        val serverNonce = raw.copyOfRange(48, 64)
        val clientPub = raw.copyOfRange(64, 129)
        val serverPub = raw.copyOfRange(129, 194)
        val ecdhShared = raw.copyOfRange(194, 226)
        val header = raw.copyOfRange(226, 238)
        val plaintextLen = ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN).getInt(238)
        val off = 242 + plaintextLen
        val plaintext = raw.copyOfRange(242, off)
        val expectedClientProof = raw.copyOfRange(off, off + 32)
        val expectedServerProof = raw.copyOfRange(off + 32, off + 64)
        val expectedC2s = raw.copyOfRange(off + 64, off + 96)
        val expectedS2c = raw.copyOfRange(off + 96, off + 128)
        val expectedFrame = raw.copyOfRange(off + 128, raw.size)

        // Verify JCA P-256 ECDH with deterministic scalars [0x11; 32] & [0x22; 32] matches Rust bit-for-bit.
        val cPriv = EcdhP256.privateKeyFromScalar(ByteArray(32) { 0x11 })
        val sPriv = EcdhP256.privateKeyFromScalar(ByteArray(32) { 0x22 })
        val cDerivedShared = EcdhP256.agree(cPriv, serverPub)
        val sDerivedShared = EcdhP256.agree(sPriv, clientPub)
        assertEquals(hex(ecdhShared), hex(cDerivedShared))
        assertEquals(hex(ecdhShared), hex(sDerivedShared))

        assertEquals(
            hex(expectedClientProof),
            hex(Auth.clientProof(key, clientNonce, serverNonce, clientPub, serverPub)),
        )
        assertEquals(
            hex(expectedServerProof),
            hex(Auth.serverProof(key, clientNonce, serverNonce, clientPub, serverPub)),
        )

        val (c2s, s2c) = AeadSession.deriveDirectionalKeys(key, ecdhShared, clientNonce, serverNonce)
        assertEquals(hex(expectedC2s), hex(c2s))
        assertEquals(hex(expectedS2c), hex(s2c))
        assertFalse(c2s.contentEquals(s2c))

        val client = AeadSession.derive(key, ecdhShared, clientNonce, serverNonce, AeadRole.CLIENT)
        val server = AeadSession.derive(key, ecdhShared, clientNonce, serverNonce, AeadRole.SERVER)
        try {
            val kind = FrameKind.fromCode(header[3].toInt() and 0xFF)
            val streamId =
                ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN).getInt(4).toLong() and 0xFFFFFFFFL
            val frame = Frame(kind, streamId, plaintext, header[2].toInt() and AeadSession.FLAG_ENCRYPTED.inv())
            val sealed = client.sealFrame(frame)
            assertEquals(hex(expectedFrame), hex(sealed))

            val opened = server.openFrame(header, payloadOf(sealed))
            assertEquals(kind, opened.kind)
            assertEquals(streamId, opened.streamId)
            assertArrayEquals(plaintext, opened.payload)
        } finally {
            client.close()
            server.close()
        }
    }

    @Test
    fun tamperedCiphertextIsRejected() {
        session(AeadRole.CLIENT).use { client ->
            session(AeadRole.SERVER).use { server ->
                val wire = client.sealFrame(Frame(FrameKind.Push, 1, "secret".toByteArray()))
                val bad = wire.copyOf()
                bad[bad.size - 1] = (bad[bad.size - 1].toInt() xor 0x01).toByte()
                assertThrows(ProtocolException::class.java) { open(server, bad) }
            }
        }
    }

    @Test
    fun tamperedHeaderAadIsRejected() {
        session(AeadRole.CLIENT).use { client ->
            session(AeadRole.SERVER).use { server ->
                val wire = client.sealFrame(Frame(FrameKind.Push, 1, "secret".toByteArray()))
                val header = headerOf(wire)
                val payload = payloadOf(wire)
                for (offset in intArrayOf(2, 3, 4, 8)) {
                    val bad = header.copyOf()
                    bad[offset] = (bad[offset].toInt() xor 0x01).toByte()
                    assertThrows("header byte $offset", ProtocolException::class.java) {
                        server.openFrame(bad, payload)
                    }
                }
            }
        }
    }

    @Test
    fun missingEncryptedFlagIsRejected() {
        session(AeadRole.CLIENT).use { client ->
            session(AeadRole.SERVER).use { server ->
                val wire = client.sealFrame(Frame(FrameKind.Push, 1, "x".toByteArray()))
                val header = headerOf(wire)
                header[2] = (header[2].toInt() and AeadSession.FLAG_ENCRYPTED.inv()).toByte()
                assertThrows(ProtocolException::class.java) { server.openFrame(header, payloadOf(wire)) }
            }
        }
    }

    @Test
    fun replayAndOutOfOrderFramesAreRejected() {
        session(AeadRole.CLIENT).use { client ->
            session(AeadRole.SERVER).use { server ->
                val first = client.sealFrame(Frame(FrameKind.Push, 1, "one".toByteArray()))
                val second = client.sealFrame(Frame(FrameKind.Push, 2, "two".toByteArray()))
                assertEquals("one", String(open(server, first).payload))
                assertThrows(ProtocolException::class.java) { open(server, first) }
                assertEquals("two", String(open(server, second).payload))
                assertThrows(ProtocolException::class.java) { open(server, second) }
            }
        }
    }

    @Test
    fun crossDirectionReflectionIsRejected() {
        session(AeadRole.CLIENT).use { client ->
            session(AeadRole.SERVER).use { server ->
                val wire = client.sealFrame(Frame(FrameKind.Push, 1, "reflect".toByteArray()))
                assertThrows(ProtocolException::class.java) { open(client, wire) }
                val reply = server.sealFrame(Frame(FrameKind.Push, 2, "reply".toByteArray()))
                assertThrows(ProtocolException::class.java) { open(server, reply) }
            }
        }
    }

    @Test
    fun emptyPayloadEncryptsToTagOnlyAndRoundTrips() {
        session(AeadRole.CLIENT).use { client ->
            session(AeadRole.SERVER).use { server ->
                val wire = client.sealFrame(Frame(FrameKind.Ping, 7))
                assertEquals(ProtocolCodec.HEADER_LEN + AeadSession.TAG_LEN, wire.size)
                val header = headerOf(wire)
                assertEquals(
                    AeadSession.TAG_LEN,
                    ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN).getInt(8),
                )
                val opened = open(server, wire)
                assertEquals(FrameKind.Ping, opened.kind)
                assertEquals(7L, opened.streamId)
                assertEquals(0, opened.payload.size)
            }
        }
    }

    @Test
    fun counterOverflowFailsClosed() {
        AeadSession(ByteArray(32) { 1 }, ByteArray(32) { 2 }, sendCounter = -1L).use { session ->
            val header = ProtocolCodec.headerBytes(AeadSession.FLAG_ENCRYPTED, FrameKind.Ping, 1, AeadSession.TAG_LEN)
            assertThrows(ProtocolException::class.java) { session.seal(header, ByteArray(0)) }
        }
        AeadSession(ByteArray(32) { 1 }, ByteArray(32) { 2 }, recvCounter = -1L).use { session ->
            val header = ProtocolCodec.headerBytes(AeadSession.FLAG_ENCRYPTED, FrameKind.Ping, 1, AeadSession.TAG_LEN)
            assertThrows(ProtocolException::class.java) { session.open(header, ByteArray(AeadSession.TAG_LEN)) }
        }
    }

    @Test
    fun closeZeroizesAndRejectsFurtherUse() {
        val session = session(AeadRole.CLIENT)
        val header = ProtocolCodec.headerBytes(AeadSession.FLAG_ENCRYPTED, FrameKind.Ping, 1, AeadSession.TAG_LEN)
        session.close()
        session.close() // idempotent
        assertThrows(ProtocolException::class.java) { session.seal(header, ByteArray(0)) }
        assertThrows(ProtocolException::class.java) { session.open(header, ByteArray(AeadSession.TAG_LEN)) }
    }

    /** Reference: a fresh Cipher per frame, as the code did before Task 14. */
    private fun referenceSeal(key: ByteArray, counter: Long, header: ByteArray, plaintext: ByteArray): ByteArray {
        val nonce = ByteBuffer.allocate(12).order(ByteOrder.LITTLE_ENDIAN).putInt(0).putLong(counter).array()
        val cipher = javax.crypto.Cipher.getInstance("ChaCha20-Poly1305")
        cipher.init(
            javax.crypto.Cipher.ENCRYPT_MODE,
            javax.crypto.spec.SecretKeySpec(key, "ChaCha20"),
            javax.crypto.spec.IvParameterSpec(nonce),
        )
        cipher.updateAAD(header)
        return header + cipher.doFinal(plaintext)
    }

    @Test
    fun reusedCipherMatchesFreshCipherPerFrame() {
        val (c2s, _) = AeadSession.deriveDirectionalKeys(secret, ecdh, cn, sn)
        session(AeadRole.CLIENT).use { client ->
            for (i in 0 until 40) {
                val payload = ByteArray(i * 97) { (it * 31 + i).toByte() }
                val wire = client.sealFrame(Frame(FrameKind.Push, i.toLong(), payload))
                assertArrayEquals(referenceSeal(c2s, i.toLong(), headerOf(wire), payload), wire)
            }
        }
    }

    @Test
    fun sealFramePartsMatchesJoinedPayloadAndRoundTrips() {
        val parts = listOf(ByteArray(0), "head".toByteArray(), ByteArray(70_000) { it.toByte() }, ByteArray(1) { 9 })
        val joined = parts.fold(ByteArray(0)) { acc, p -> acc + p }
        session(AeadRole.CLIENT).use { a ->
            session(AeadRole.CLIENT).use { b ->
                session(AeadRole.SERVER).use { server ->
                    val split = a.sealFrameParts(FrameKind.Push, 5, parts)
                    val whole = b.sealFrame(Frame(FrameKind.Push, 5, joined))
                    assertArrayEquals(whole, split)
                    assertEquals(ProtocolCodec.HEADER_LEN + joined.size + AeadSession.TAG_LEN, split.size)
                    assertArrayEquals(joined, open(server, split).payload)
                }
            }
        }
    }

    @Test
    fun failedOpenDoesNotPoisonTheReusedCipher() {
        session(AeadRole.CLIENT).use { client ->
            session(AeadRole.SERVER).use { server ->
                val wire = client.sealFrame(Frame(FrameKind.Push, 1, "ok".toByteArray()))
                val bad = wire.copyOf()
                bad[ProtocolCodec.HEADER_LEN] = (bad[ProtocolCodec.HEADER_LEN].toInt() xor 1).toByte()
                assertThrows(ProtocolException::class.java) { open(server, bad) }
                // The counter did not advance, and the receive cipher re-initializes cleanly.
                assertArrayEquals("ok".toByteArray(), open(server, wire).payload)
                val next = client.sealFrame(Frame(FrameKind.Push, 2, "next".toByteArray()))
                assertArrayEquals("next".toByteArray(), open(server, next).payload)
            }
        }
    }

    /** R-59: send and receive use separate locks; both directions keep working concurrently. */
    @Test
    fun sendAndReceiveRunConcurrently() {
        val phone = session(AeadRole.SERVER)
        val mac = session(AeadRole.CLIENT)
        val frames = 300
        val inbound = (0 until frames).map { mac.sealFrame(Frame(FrameKind.Push, it.toLong(), ByteArray(4096) { b -> b.toByte() })) }
        val sealed = arrayOfNulls<ByteArray>(frames)
        val errors = java.util.concurrent.ConcurrentLinkedQueue<Throwable>()
        val sender = Thread {
            runCatching { for (i in 0 until frames) sealed[i] = phone.sealFrame(Frame(FrameKind.Push, i.toLong(), byteArrayOf(i.toByte()))) }
                .onFailure { errors += it }
        }
        val receiver = Thread {
            runCatching { for (w in inbound) open(phone, w) }.onFailure { errors += it }
        }
        sender.start(); receiver.start(); sender.join(); receiver.join()
        assertEquals(emptyList<Throwable>(), errors.toList())
        for (i in 0 until frames) assertArrayEquals(byteArrayOf(i.toByte()), open(mac, sealed[i]!!).payload)
        phone.close()
        mac.close()
    }

    /** Full CompanionSession integration: encrypted PING/PONG over v3 PFS, then a tampered frame drops it. */
    @Test
    fun companionSessionSpeaksEncryptedFramesAndDropsOnTamper() {
        val helloBody = Rpc.encodeHello(35, "0.1.0", "Test")
        val lo = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
        ServerSocket(0, 1, lo).use { srv ->
            Socket(lo, srv.localPort).use { client ->
                client.soTimeout = 5_000
                srv.accept().use { server ->
                    val session = CompanionSession(server.getInputStream(), server.getOutputStream(), controlAuth(secret, server, sn), helloProvider = { helloBody },
                    )
                    val thread = Thread { runCatching { session.run() } }.apply {
                        isDaemon = true
                        start()
                    }

                    val clientKp = EcdhP256.generateKeyPair()
                    ProtocolCodec.writeFrame(
                        client.getOutputStream(),
                        Frame(FrameKind.AuthHello, 0, byteArrayOf(Auth.VERSION.toByte()) + cn + clientKp.publicBytes),
                    )
                    val ch = ProtocolCodec.readFrame(client.getInputStream())
                    assertEquals(FrameKind.AuthChallenge, ch.kind)
                    val srvNonce = ch.payload.copyOfRange(0, Auth.NONCE_LEN)
                    val srvPub = ch.payload.copyOfRange(Auth.NONCE_LEN, Auth.NONCE_LEN + EcdhP256.PUB_KEY_LEN)

                    ProtocolCodec.writeFrame(
                        client.getOutputStream(),
                        Frame(FrameKind.AuthHello, 0, Auth.clientProof(secret, cn, srvNonce, clientKp.publicBytes, srvPub), Auth.FLAG_PROOF),
                    )
                    assertEquals(FrameKind.AuthOk, ProtocolCodec.readFrame(client.getInputStream()).kind)

                    val shared = EcdhP256.agree(clientKp.privateKey, srvPub)
                    AeadSession.derive(secret, shared, cn, srvNonce, AeadRole.CLIENT).use { aead ->
                        Arrays.fill(shared, 0)
                        clientKp.destroy()
                        ProtocolCodec.writeEncrypted(client.getOutputStream(), aead, Frame(FrameKind.Ping, 42))
                        val pong = ProtocolCodec.readEncrypted(client.getInputStream(), aead)
                        assertEquals(FrameKind.Pong, pong.kind)
                        assertEquals(42L, pong.streamId)

                        val tampered = aead.sealFrame(Frame(FrameKind.Ping, 43))
                        tampered[tampered.size - 1] = (tampered[tampered.size - 1].toInt() xor 0x01).toByte()
                        client.getOutputStream().write(tampered)
                        client.getOutputStream().flush()
                    }

                    val deadline = System.currentTimeMillis() + 3_000
                    while (session.authenticated && System.currentTimeMillis() < deadline) Thread.sleep(10)
                    assertFalse("tampered frame must close the session", session.authenticated)
                    thread.join(2_000)
                    assertFalse(thread.isAlive)
                }
            }
        }
    }

    @Test
    fun theCipherIsAskedForByTheNameThisAndroidKnows() {
        assertEquals("ChaCha20-Poly1305", ChaChaPoly.nameKnownBy {})
        val android9 = ChaChaPoly.nameKnownBy { if ('/' !in it) throw java.security.NoSuchAlgorithmException(it) }
        assertEquals("ChaCha20/Poly1305/NoPadding", android9)
    }
}
