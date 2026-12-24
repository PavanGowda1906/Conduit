package com.conduit.companion

import java.io.IOException
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test

/**
 * The phone side of the encrypted ADB bridge, end to end over loopback: this test plays the Mac
 * on one socket and a fake `adbd` on another.
 */
class AdbBridgeSessionTest {
    private val lo: InetAddress = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
    private val key = ByteArray(32) { 7 }
    private val shared = ByteArray(32) { 9 }
    private val cn = ByteArray(16) { 1 }
    private val sn = ByteArray(16) { 2 }

    private lateinit var listener: ServerSocket
    private lateinit var mac: Socket
    private lateinit var phone: Socket
    private lateinit var macAead: AeadSession
    private lateinit var session: AdbBridgeSession
    private lateinit var adbd: ServerSocket
    private lateinit var sessionThread: Thread

    @Volatile
    private var policy = AdbBridgeStatus(true, ARMED_PORT)
    private val requestedPorts = Collections.synchronizedList(mutableListOf<Int>())
    private val sessionEnded = CountDownLatch(1)

    /** Fake adbd: uppercases what it reads, or runs [adbdBehaviour] when set. */
    /** When set, the dial to adbd waits for it (a slow connect). */
    @Volatile
    private var dialGate: CountDownLatch? = null

    /** When set, the dial to adbd is refused. */
    @Volatile
    private var refuseDial = false

    @Volatile
    private var adbdBehaviour: ((Socket) -> Unit)? = null

    @Before
    fun setUp() {
        adbd = ServerSocket(0, 8, lo)
        Thread {
            while (!adbd.isClosed) {
                val s = try {
                    adbd.accept()
                } catch (_: IOException) {
                    return@Thread
                }
                Thread {
                    s.use { sock ->
                        val custom = adbdBehaviour
                        if (custom != null) custom(sock) else echoUppercase(sock)
                    }
                }.apply { isDaemon = true; start() }
            }
        }.apply { isDaemon = true; start() }

        listener = ServerSocket(0, 1, lo)
        mac = Socket(lo, listener.localPort).apply { soTimeout = 5_000 }
        phone = listener.accept()
        macAead = AeadSession.derive(key, shared, cn, sn, AeadRole.CLIENT)
        val phoneAead = AeadSession.derive(key, shared, cn, sn, AeadRole.SERVER)
        session = AdbBridgeSession(
            phoneAead, phone.getInputStream(), phone.getOutputStream(),
            policy = { policy },
            // Production connects to 127.0.0.1:<port>; the test records the requested port and
            // reaches the fake adbd wherever the OS put it.
            connect = { port ->
                requestedPorts += port
                dialGate?.await(5, TimeUnit.SECONDS)
                if (refuseDial) throw java.net.ConnectException("refused")
                Socket(lo, adbd.localPort)
            },
            maxStreams = 2,
            onClosed = { sessionEnded.countDown() },
        )
        sessionThread = Thread { runCatching { session.run() } }.apply { isDaemon = true; start() }
    }

    @After
    fun tearDown() {
        runCatching { session.close() }
        runCatching { mac.close() }
        runCatching { phone.close() }
        runCatching { listener.close() }
        runCatching { adbd.close() }
        runCatching { macAead.close() }
    }

    private fun echoUppercase(sock: Socket) {
        val buf = ByteArray(64 * 1024)
        val input = sock.getInputStream()
        val out = sock.getOutputStream()
        try {
            while (true) {
                val n = input.read(buf)
                if (n < 0) return
                for (i in 0 until n) {
                    val b = buf[i].toInt()
                    if (b in 'a'.code..'z'.code) buf[i] = (b - 32).toByte()
                }
                out.write(buf, 0, n)
                out.flush()
            }
        } catch (_: IOException) {
        }
    }

    private fun send(frame: Frame) = ProtocolCodec.writeEncrypted(mac.getOutputStream(), macAead, frame)

    private fun send(id: Long, m: StreamMessage) = send(StreamWire.frame(id, m))

    private fun recv(): Frame = ProtocolCodec.readEncrypted(mac.getInputStream(), macAead)

    private fun recvStream(): Pair<Long, StreamMessage> {
        while (true) {
            val f = recv()
            if (f.kind == FrameKind.Stream) return StreamWire.fromFrame(f)
        }
    }

    /** Reads DATA for [id] until [n] bytes arrive; fails on anything unexpected. */
    private fun recvData(id: Long, n: Int): ByteArray {
        val out = java.io.ByteArrayOutputStream()
        while (out.size() < n) {
            val (sid, m) = recvStream()
            assertEquals(id, sid)
            when (m) {
                is StreamMessage.Data -> out.write(m.bytes)
                is StreamMessage.Credit -> Unit
                else -> fail("unexpected $m")
            }
        }
        return out.toByteArray()
    }

    private fun expectClose(id: Long): StreamCloseReason {
        while (true) {
            val (sid, m) = recvStream()
            if (m is StreamMessage.Close) {
                assertEquals(id, sid)
                return m.reason
            }
        }
    }

    @Test
    fun `adb bytes round trip to the local adbd`() {
        send(1, StreamMessage.Open)
        send(1, StreamMessage.Data("host:version".toByteArray()))
        assertArrayEquals("HOST:VERSION".toByteArray(), recvData(1, 12))
        assertEquals(listOf(ARMED_PORT), requestedPorts.toList())
    }

    @Test
    fun `ping is answered on the bridge session`() {
        send(Frame(FrameKind.Ping, 42))
        val pong = recv()
        assertEquals(FrameKind.Pong, pong.kind)
        assertEquals(42L, pong.streamId)
    }

    @Test
    fun `a slow adbd connect never blocks the session reader (R-63)`() {
        val gate = CountDownLatch(1)
        dialGate = gate
        send(1, StreamMessage.Open)
        // Sent while the dial is still waiting; held in the stream until it connects.
        send(1, StreamMessage.Data("host:version".toByteArray()))
        send(Frame(FrameKind.Ping, 7))
        val pong = recv()
        assertEquals(FrameKind.Pong, pong.kind)
        assertEquals(7L, pong.streamId)
        gate.countDown()
        assertArrayEquals("HOST:VERSION".toByteArray(), recvData(1, 12))
    }

    @Test
    fun `the switch is read on every open`() {
        policy = AdbBridgeStatus.DISABLED
        send(1, StreamMessage.Open)
        assertEquals(StreamCloseReason.Disabled, expectClose(1))
        policy = AdbBridgeStatus(enabled = true)
        send(2, StreamMessage.Open)
        assertEquals(StreamCloseReason.NotArmed, expectClose(2))
        assertTrue("nothing may be dialled without an armed port", requestedPorts.isEmpty())
    }

    @Test
    fun `the stream cap is enforced`() {
        send(1, StreamMessage.Open)
        send(2, StreamMessage.Open)
        send(3, StreamMessage.Open)
        assertEquals(StreamCloseReason.TooManyStreams, expectClose(3))
    }

    @Test
    fun `an unreachable adbd closes the stream with ConnectFailed`() {
        // Closing the fake adbd is not enough: a connect can still land in its queue while it closes.
        refuseDial = true
        send(1, StreamMessage.Open)
        assertEquals(StreamCloseReason.ConnectFailed, expectClose(1))
    }

    @Test
    fun `adbd closing its end ends the stream normally`() {
        adbdBehaviour = { sock -> sock.getOutputStream().apply { write("OKAY".toByteArray()); flush() } }
        send(1, StreamMessage.Open)
        assertArrayEquals("OKAY".toByteArray(), recvData(1, 4))
        assertEquals(StreamCloseReason.Normal, expectClose(1))
    }

    /** A control frame on a bridge session must end it: the bridge never reaches the RPC surface. */
    @Test
    fun `an rpc request closes the bridge session`() {
        send(Frame(FrameKind.RpcRequest, 1, ByteArray(0)))
        assertTrue(sessionEnded.await(5, TimeUnit.SECONDS))
        assertTrue(session.isClosed)
    }

    @Test
    fun `opening the same stream twice closes the session`() {
        send(1, StreamMessage.Open)
        send(1, StreamMessage.Open)
        assertTrue(sessionEnded.await(5, TimeUnit.SECONDS))
    }

    /** Mirror of the Rust SendWindow ceiling: a grant beyond one window is a protocol error. */
    @Test
    fun `credit beyond the initial window closes the stream`() {
        send(1, StreamMessage.Open)
        // The window is still full, so even one byte of extra credit is too much.
        send(1, StreamMessage.Credit(1))
        assertEquals(StreamCloseReason.ProtocolError, expectClose(1))
    }

    /** adbd floods: the phone must stop at one window and resume only on credit. */
    @Test
    fun `the phone sends at most one window without credit`() {
        val total = StreamWire.INITIAL_WINDOW * 2
        adbdBehaviour = { sock ->
            val out = sock.getOutputStream()
            val chunk = ByteArray(16 * 1024) { 'z'.code.toByte() }
            try {
                var sent = 0
                while (sent < total) {
                    out.write(chunk); sent += chunk.size
                }
                out.flush()
                Thread.sleep(5_000)
            } catch (_: IOException) {
            } catch (_: InterruptedException) {
            }
        }
        send(1, StreamMessage.Open)
        val first = recvData(1, StreamWire.INITIAL_WINDOW)
        assertEquals(StreamWire.INITIAL_WINDOW, first.size)
        // Nothing more arrives until the Mac returns credit.
        mac.soTimeout = 400
        try {
            val (_, m) = recvStream()
            fail("phone overran its window with $m")
        } catch (_: SocketTimeoutException) {
        }
        mac.soTimeout = 5_000
        send(1, StreamMessage.Credit(StreamWire.MAX_CHUNK))
        val more = recvData(1, StreamWire.MAX_CHUNK)
        assertEquals(StreamWire.MAX_CHUNK, more.size)
    }

    /** The Mac must not push more than one window: the phone refuses to buffer it. */
    @Test
    fun `inbound data beyond one window closes the stream`() {
        // adbd that never reads, so nothing drains.
        val hold = CountDownLatch(1)
        adbdBehaviour = { _ -> hold.await(5, TimeUnit.SECONDS) }
        send(1, StreamMessage.Open)
        val chunk = ByteArray(StreamWire.MAX_CHUNK)
        val chunks = StreamWire.INITIAL_WINDOW / StreamWire.MAX_CHUNK + 64
        var reason: StreamCloseReason? = null
        val reader = Thread {
            runCatching { reason = expectClose(1) }
        }.apply { isDaemon = true; start() }
        try {
            repeat(chunks) { send(1, StreamMessage.Data(chunk)) }
        } catch (_: IOException) {
            // The phone may stop reading once it fails the stream; that is fine.
        }
        reader.join(5_000)
        hold.countDown()
        assertEquals(StreamCloseReason.ProtocolError, reason)
    }

    @Test
    fun `closing the session closes adbd connections`() {
        val gotEof = CountDownLatch(1)
        adbdBehaviour = { sock ->
            if (sock.getInputStream().read() < 0) gotEof.countDown()
        }
        send(1, StreamMessage.Open)
        // Let the connect land before tearing down.
        Thread.sleep(200)
        session.close()
        assertTrue("adbd must see its connection end", gotEof.await(5, TimeUnit.SECONDS))
        assertTrue(session.isClosed)
    }

    private companion object {
        const val ARMED_PORT = 64946
    }
}
