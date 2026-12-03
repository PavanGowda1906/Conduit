package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class ShareCodecTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    private fun filesEvent() = ShareEvent(
        0x0102030405060708L,
        ShareContent.Files(
            listOf(
                SharedFileMeta("IMG_0001.jpg", "image/jpeg", 123_456),
                SharedFileMeta("notes.txt", "text/plain", 9),
            ),
        ),
    )

    /** Same vector the Rust `share::tests::share_golden_bytes` test checks. */
    @Test
    fun filesEventMatchesRustGoldenBytes() {
        val golden = File("../../crates/conduit-protocol/testdata/share_files.hex").readText().trim()
        assertEquals(golden, hex(ShareCodec.encodeEvent(filesEvent())))
        assertEquals(filesEvent(), ShareCodec.decodeEvent(ShareCodec.encodeEvent(filesEvent())))
    }

    @Test
    fun urlTextAndClipboardRoundTrip() {
        for (c in listOf(
            ShareContent.Url("https://example.com/a?b=c#d"),
            ShareContent.Text("hello\nworld"),
            ShareContent.Clipboard("секрет"),
        )) {
            val ev = ShareEvent(5, c)
            assertEquals(ev, ShareCodec.decodeEvent(ShareCodec.encodeEvent(ev)))
        }
    }

    @Test
    fun urlAllowlistAcceptsOnlyHttpAndHttps() {
        for (ok in listOf("http://a.b", "https://example.com/x?y=1", "HTTPS://EXAMPLE.COM", "http://10.0.0.1:8080/p")) {
            assertTrue(ok, ShareCodec.isAllowedShareUrl(ok))
        }
        for (bad in listOf(
            "", "javascript:alert(1)", "file:///etc/passwd", "intent://x#Intent;end", "content://media/1",
            "ftp://example.com", "data:text/html,hi", "https://", "http:///path", "https://exa mple.com",
            "https://example.com/\n", "//example.com", "example.com", " https://example.com",
        )) {
            assertFalse(bad, ShareCodec.isAllowedShareUrl(bad))
        }
        assertFalse(ShareCodec.isAllowedShareUrl("https://a.b/" + "x".repeat(ShareCodec.MAX_URL_LEN)))
    }

    @Test
    fun rejectsInvalidEventsAndMalformedBodies() {
        val bad = listOf(
            ShareEvent(0, ShareContent.Text("x")),
            ShareEvent(1, ShareContent.Url("javascript:1")),
            ShareEvent(1, ShareContent.Text("")),
            ShareEvent(1, ShareContent.Text("x".repeat(ShareCodec.MAX_TEXT_BYTES + 1))),
            ShareEvent(1, ShareContent.Files(emptyList())),
            ShareEvent(1, ShareContent.Files(listOf(SharedFileMeta("../x", "a/b", 1)))),
            ShareEvent(1, ShareContent.Files(listOf(SharedFileMeta("..", "a/b", 1)))),
            ShareEvent(1, ShareContent.Files(listOf(SharedFileMeta("a.bin", "a/b", ShareCodec.MAX_FILE_BYTES + 1)))),
        )
        for (ev in bad) assertThrows(ev.toString(), ProtocolException::class.java) { ShareCodec.encodeEvent(ev) }
        val good = ShareCodec.encodeEvent(filesEvent())
        assertThrows(ProtocolException::class.java) { ShareCodec.decodeEvent(good + 0) }
        assertThrows(ProtocolException::class.java) { ShareCodec.decodeEvent(good.copyOf(good.size - 1)) }
        assertThrows(ProtocolException::class.java) { ShareCodec.decodeEvent(good.copyOf().also { it[8] = 9 }) }
    }

    @Test
    fun readSharedReleaseAndOpenBodies() {
        val read = WireWriter().u64(7).u16(2).u64(1L shl 33).u32(65_536).bytes()
        assertEquals(ReadSharedRequest(7, 2, 1L shl 33, 65_536), ShareCodec.decodeReadShared(read))
        for (bad in listOf(
            WireWriter().u64(7).u16(0).u64(0).u32(0).bytes(),
            WireWriter().u64(7).u16(0).u64(0).u32((ShareCodec.MAX_READ_CHUNK + 1).toLong()).bytes(),
            WireWriter().u64(0).u16(0).u64(0).u32(1).bytes(),
            read + 0,
        )) {
            assertThrows(ProtocolException::class.java) { ShareCodec.decodeReadShared(bad) }
        }
        assertEquals(9L, ShareCodec.decodeReleaseShared(WireWriter().u64(9).bytes()))
        assertThrows(ProtocolException::class.java) { ShareCodec.decodeReleaseShared(WireWriter().u64(0).bytes()) }

        assertEquals(
            "https://example.com",
            ShareCodec.decodeOpenUrl(WireWriter().string("https://example.com", 2048).bytes()),
        )
        assertThrows(ProtocolException::class.java) {
            ShareCodec.decodeOpenUrl(WireWriter().string("javascript:alert(1)", 2048).bytes())
        }
        assertEquals(
            "/Download/Conduit/a.pdf",
            ShareCodec.decodeOpenFile(WireWriter().string("/Download/Conduit/a.pdf", 4096).bytes()),
        )
        for (path in listOf(
            "/Download/Conduit/", "/Download/Conduit/../x", "/Download/Conduit//x", "/Download/Other/x",
            "/sdcard/Download/Conduit/x", "/Download/Conduit/a/", "Download/Conduit/x",
        )) {
            assertFalse(path, ShareCodec.isOpenFilePath(path))
        }
    }

    @Test
    fun toStringNeverContainsPrivateContent() {
        val s = listOf(
            ShareContent.Url("https://secret.example/token"),
            ShareContent.Clipboard("hunter2"),
            ShareContent.Files(listOf(SharedFileMeta("pw.txt", "a/b", 1))),
        ).joinToString { it.toString() } + SharedFileMeta("pw.txt", "a/b", 1)
        assertFalse(s.contains("secret") || s.contains("hunter2") || s.contains("pw.txt"))
    }
}
