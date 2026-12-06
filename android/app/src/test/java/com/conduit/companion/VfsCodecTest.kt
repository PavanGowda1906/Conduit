package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class VfsCodecTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }
    private fun str(s: String): ByteArray = WireWriter().string(s, 4096).bytes()

    private val entry = FileEntry("/DCIM/Camera/IMG_0001.jpg", "IMG_0001.jpg", false, 3_456_789L, 1_700_000_000_123L, "image/jpeg")

    /** Same vector the Rust `vfs::tests::file_entry_golden_bytes` test checks. */
    @Test
    fun fileEntryMatchesRustGoldenBytes() {
        val golden = File("../../crates/conduit-protocol/testdata/file_entry.hex").readText().trim()
        val bytes = VfsCodec.encodeEntry(entry)
        assertEquals(golden, hex(bytes))
        val r = WireReader(bytes)
        assertEquals(entry, VfsCodec.readEntry(r))
        r.finish()
    }

    @Test
    fun responseEncodings() {
        val page = VfsCodec.encodeListPage(ListPage(listOf(entry), true))
        assertArrayEquals(byteArrayOf(1, 0, 0, 0) + VfsCodec.encodeEntry(entry) + byteArrayOf(1), page)
        val media = VfsCodec.encodeMediaPage(MediaPage(listOf(entry), 1234))
        assertArrayEquals(byteArrayOf(0xD2.toByte(), 0x04, 0, 0, 1, 0, 0, 0) + VfsCodec.encodeEntry(entry), media)
        assertEquals(25, VfsCodec.encodeStorage(StorageSummary(1, 2, 3, true)).size)
        val head = VfsCodec.encodeReadHeader(ReadChunk(10, true, ByteArray(4)))
        assertArrayEquals(byteArrayOf(10, 0, 0, 0, 0, 0, 0, 0, 1, 4, 0, 0, 0), head)
        assertArrayEquals(byteArrayOf(7, 0, 0, 0), VfsCodec.encodeWriteId(7))
        val thumb = VfsCodec.encodeThumbnail(Thumbnail("image/jpeg", byteArrayOf(1, 2)))
        assertArrayEquals(str("image/jpeg") + byteArrayOf(2, 0, 0, 0, 1, 2), thumb)
        assertThrows(ProtocolException::class.java) {
            VfsCodec.encodeThumbnail(Thumbnail("image/jpeg", ByteArray(VfsCodec.MAX_THUMB_BYTES + 1)))
        }
    }

    @Test
    fun decodesRequests() {
        val list = VfsCodec.decodeList(str("/DCIM") + WireWriter().u32(10).u32(200).bytes())
        assertEquals(Triple("/DCIM", 10L, 200L), Triple(list.path, list.offset, list.limit))
        val read = VfsCodec.decodeRead(str("/a") + WireWriter().u64(1L shl 40).u32(VfsCodec.MAX_CHUNK.toLong()).bytes())
        assertEquals(1L shl 40, read.offset)
        val chunk = VfsCodec.decodeWriteChunk(WireWriter().u32(0xDEADBEEFL).u64(3).blob(byteArrayOf(9, 8), VfsCodec.MAX_CHUNK).bytes())
        assertEquals(0xDEADBEEFL, chunk.writeId)
        assertEquals(2, chunk.data.remaining())
        val ren = VfsCodec.decodeRename(str("/a") + str("/b c") + byteArrayOf(1))
        assertTrue(ren.overwrite && ren.to == "/b c")
        val q = VfsCodec.decodeMediaQuery(byteArrayOf(5) + str("img") + WireWriter().u32(0).u32(50).bytes())
        assertEquals(MediaCategory.WhatsApp, q.category)
        assertEquals(256, VfsCodec.decodeThumb(str("/a.jpg") + byteArrayOf(0, 1)).maxPx)
        // Same bytes as Rust `vfs::tests::search_request_golden_bytes`.
        val search = VfsCodec.decodeSearch(hexBytes("05002f4443494d0300696d67f4010000"))
        assertEquals(Triple("/DCIM", "img", 500L), Triple(search.root, search.query, search.limit))
        assertThrows(ProtocolException::class.java) { VfsCodec.decodeSearch(str("/") + str(" ") + WireWriter().u32(5).bytes()) }
        assertThrows(ProtocolException::class.java) { VfsCodec.decodeSearch(str("rel") + str("a") + WireWriter().u32(5).bytes()) }
    }

    private fun hexBytes(h: String) = ByteArray(h.length / 2) { h.substring(it * 2, it * 2 + 2).toInt(16).toByte() }

    @Test
    fun rejectsMalformedRequests() {
        val cases = listOf(
            str("relative"),
            str("/a") + byteArrayOf(0),
            str("/a") + WireWriter().u64(0).u32(VfsCodec.MAX_CHUNK + 1L).bytes(),
            WireWriter().u32(1).u64(0).u32(VfsCodec.MAX_CHUNK + 1L).bytes(),
            byteArrayOf(9) + str("") + WireWriter().u32(0).u32(1).bytes(),
            byteArrayOf(2, 0, 0xC3.toByte(), 0x28),
            str("/a") + byteArrayOf(2),
        )
        assertThrows(ProtocolException::class.java) { VfsCodec.decodePath(cases[0]) }
        assertThrows(ProtocolException::class.java) { VfsCodec.decodePath(cases[1]) }
        assertThrows(ProtocolException::class.java) { VfsCodec.decodeRead(cases[2]) }
        assertThrows(ProtocolException::class.java) { VfsCodec.decodeWriteChunk(cases[3]) }
        assertThrows(ProtocolException::class.java) { VfsCodec.decodeMediaQuery(cases[4]) }
        assertThrows(ProtocolException::class.java) { VfsCodec.decodePath(cases[5]) }
        assertThrows(ProtocolException::class.java) { VfsCodec.decodeDelete(cases[6]) }
    }
}
