package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.io.PipedInputStream
import java.io.PipedOutputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class ShellClipboardAgentTest {
    private val png = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A, 1, 2)
    private val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 0, 0)
    private val webp = "RIFF".toByteArray() + byteArrayOf(0, 0, 0, 0) + "WEBPVP8 ".toByteArray()

    @Test
    fun textFrameLayoutIsLittleEndianCl() {
        val f = ShellClipFrames.encodeText("hi")!!
        assertArrayEquals(byteArrayOf(0x4C, 0x43, 1, 2, 0, 0, 0, 'h'.code.toByte(), 'i'.code.toByte()), f)
    }

    @Test
    fun keepaliveIsAnEmptyKindZeroFrame() {
        assertArrayEquals(byteArrayOf(0x4C, 0x43, 0, 0, 0, 0, 0), ShellClipFrames.keepalive())
        assertTrue(ShellClipFrames.decode(ShellClipFrames.keepalive()) is ShellClipFrames.Frame.Keepalive)
        assertThrows(IllegalArgumentException::class.java) { ShellClipFrames.decode(byteArrayOf(0x4C, 0x43, 0, 1, 0, 0, 0, 9)) }
    }

    @Test
    fun textRoundTripKeepsUnicode() {
        val d = ShellClipFrames.decode(ShellClipFrames.encodeText("héllo ✓")!!) as ShellClipFrames.Frame.Text
        assertEquals("héllo ✓", d.text)
    }

    @Test
    fun textBoundsAreEnforced() {
        assertNull(ShellClipFrames.encodeText(""))
        assertNotNull(ShellClipFrames.encodeText("a".repeat(DeviceCodec.MAX_CLIP_TEXT_BYTES)))
        assertNull(ShellClipFrames.encodeText("a".repeat(DeviceCodec.MAX_CLIP_TEXT_BYTES + 1)))
        // limit is in UTF-8 bytes, not chars
        assertNull(ShellClipFrames.encodeText("é".repeat(DeviceCodec.MAX_CLIP_TEXT_BYTES / 2 + 1)))
    }

    @Test
    fun imageLayoutAndRoundTripForAllFormats() {
        for ((mime, bytes) in listOf("image/png" to png, "image/jpeg" to jpeg, "image/webp" to webp)) {
            val f = ShellClipFrames.encodeImage(mime, bytes)!!
            assertEquals(0x4C.toByte(), f[0]); assertEquals(0x43.toByte(), f[1]); assertEquals(2.toByte(), f[2])
            val len = (f[3].toInt() and 0xFF) or ((f[4].toInt() and 0xFF) shl 8) or ((f[5].toInt() and 0xFF) shl 16) or ((f[6].toInt() and 0xFF) shl 24)
            assertEquals(f.size - 7, len)
            assertEquals(mime.length, (f[7].toInt() and 0xFF) or ((f[8].toInt() and 0xFF) shl 8))
            val d = ShellClipFrames.decode(f) as ShellClipFrames.Frame.Image
            assertEquals(mime, d.mime)
            assertArrayEquals(bytes, d.bytes)
        }
    }

    @Test
    fun imagesAreMagicByteAndSizeValidated() {
        assertNull(ShellClipFrames.encodeImage("image/jpeg", png))
        assertNull(ShellClipFrames.encodeImage("image/png", "not an image".toByteArray()))
        assertNull(ShellClipFrames.encodeImage("image/gif", "GIF89a".toByteArray()))
        assertNull(ShellClipFrames.encodeImage("image/png", ByteArray(0)))
        val big = png.copyOf(DeviceCodec.MAX_CLIP_IMAGE_BYTES + 1)
        assertNull(ShellClipFrames.encodeImage("image/png", big))
        assertNotNull(ShellClipFrames.encodeImage("image/png", png.copyOf(DeviceCodec.MAX_CLIP_IMAGE_BYTES)))
    }

    @Test
    fun decoderRejectsMalformedFrames() {
        val good = ShellClipFrames.encodeText("hello")!!
        assertThrows(IllegalArgumentException::class.java) { ShellClipFrames.decode(good.copyOf(3)) }
        assertThrows(IllegalArgumentException::class.java) { ShellClipFrames.decode(good.copyOf(good.size - 1)) }
        assertThrows(IllegalArgumentException::class.java) { ShellClipFrames.decode(good + byteArrayOf(0)) }
        assertThrows(IllegalArgumentException::class.java) { ShellClipFrames.decode(good.clone().also { it[0] = 0 }) }
        assertThrows(IllegalArgumentException::class.java) { ShellClipFrames.decode(good.clone().also { it[2] = 9 }) }
        val badUtf8 = byteArrayOf(0x4C, 0x43, 1, 2, 0, 0, 0, 0xFF.toByte(), 0xFE.toByte())
        assertThrows(IllegalArgumentException::class.java) { ShellClipFrames.decode(badUtf8) }
        val imageWithMismatch = ShellClipFrames.encodeImage("image/png", png)!!.also {
            // overwrite PNG magic so mime and content disagree
            it[it.size - 3] = 0
            it[it.size - 10] = 0
        }
        assertThrows(IllegalArgumentException::class.java) { ShellClipFrames.decode(imageWithMismatch) }
    }

    @Test
    fun sensitiveClipsNeverProduceAFrame() {
        assertNull(ShellClipFrames.frameFor(true, "password", null) { null })
        assertNull(ShellClipFrames.frameFor(true, null, "image/png") { png })
        assertNotNull(ShellClipFrames.frameFor(false, "plain", null) { null })
    }

    @Test
    fun sensitiveFlagReadsTheFrameworkExtraKey() {
        assertEquals("android.content.extra.IS_SENSITIVE", ShellClipFrames.EXTRA_IS_SENSITIVE)
        assertTrue(ShellClipFrames.isSensitive { it == "android.content.extra.IS_SENSITIVE" })
        assertFalse(ShellClipFrames.isSensitive { false })
    }

    @Test
    fun imagePathHandlesUnreadableUrisAndOversize() {
        // third-party content:// URI the shell user may not open
        assertNull(ShellClipFrames.frameFor(false, null, "image/png") { throw SecurityException("denied") })
        assertNull(ShellClipFrames.frameFor(false, null, "image/png") { throw IOException("gone") })
        assertNull(ShellClipFrames.frameFor(false, null, "image/png") { null })
        assertNull(ShellClipFrames.frameFor(false, null, null) { png })
        assertNotNull(ShellClipFrames.frameFor(false, null, "image/png") { png })
        // text takes precedence over an image in the same clip
        val f = ShellClipFrames.decode(ShellClipFrames.frameFor(false, "t", "image/png") { png }!!)
        assertTrue(f is ShellClipFrames.Frame.Text)
    }

    @Test
    fun frameToStringNeverShowsContent() {
        assertFalse(ShellClipFrames.Frame.Text("secret").toString().contains("secret"))
    }

    @Test
    fun readBoundedStopsAtTheLimit() {
        assertArrayEquals(png, ShellClipboardAgent.readBounded(ByteArrayInputStream(png), png.size))
        assertNull(ShellClipboardAgent.readBounded(ByteArrayInputStream(png), png.size - 1))
    }

    @Test
    fun watchdogFiresOnEof() {
        val fired = CountDownLatch(1)
        startStdinWatchdog(ByteArrayInputStream(ByteArray(10))) { fired.countDown() }
        assertTrue(fired.await(2, TimeUnit.SECONDS))
    }

    @Test
    fun watchdogFiresOnIoErrorAndOnlyAfterInputStops() {
        val fired = CountDownLatch(1)
        startStdinWatchdog(object : InputStream() {
            override fun read(): Int = throw IOException("closed")
        }) { fired.countDown() }
        assertTrue(fired.await(2, TimeUnit.SECONDS))

        val pipeOut = PipedOutputStream()
        val pipeIn = PipedInputStream(pipeOut)
        val count = AtomicInteger()
        val done = CountDownLatch(1)
        val t = startStdinWatchdog(pipeIn) { count.incrementAndGet(); done.countDown() }
        pipeOut.write(1)
        Thread.sleep(100)
        assertEquals(0, count.get())
        assertTrue(t.isDaemon)
        pipeOut.close()
        assertTrue(done.await(2, TimeUnit.SECONDS))
        assertEquals(1, count.get())
    }
}
