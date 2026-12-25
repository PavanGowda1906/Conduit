package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class PlayerCodecTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    /** The same file the Rust `player::tests` read: one `name hex` per line. */
    private val golden = File("../../crates/conduit-protocol/testdata/player.hex").readLines()
        .filter { it.isNotBlank() }.associate { it.substringBefore(' ') to it.substringAfter(' ').trim() }

    private val pkg = "com.example.music"
    private val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xD9.toByte())
    private val png = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A, 9)

    private fun sample() = PlayerState(
        available = true,
        packageName = pkg,
        isAdvancing = true,
        positionMs = 17_963,
        durationMs = 261_000,
        speedMilli = 1_000,
        canSeek = true,
        canSetSpeed = true,
        ratingKind = PlayerRatingKind.Thumbs,
        rating = PlayerRating.Up,
        volume = 7,
        volumeMax = 15,
        artworkId = 0xCAFEF00D.toInt(),
        buttons = listOf(PlayerButton("LIKE", "Like", 0x7F080011), PlayerButton("REPEAT", "Repeat Öff", 0)),
    )

    @Test
    fun stateMatchesRustGoldenBytes() {
        val bytes = PlayerCodec.encodeState(sample())
        assertEquals(golden.getValue("state"), hex(bytes))
        assertEquals(sample(), PlayerCodec.decodeState(bytes))
    }

    @Test
    fun commandsMatchRustGoldenBytes() {
        mapOf(
            "seek" to PlayerAction.Seek(95_000),
            "button" to PlayerAction.Button("LIKE"),
            "rate" to PlayerAction.Rate(PlayerRating.Down),
            "speed" to PlayerAction.Speed(1_250),
            "volume" to PlayerAction.Volume(9),
        ).forEach { (name, action) ->
            val bytes = PlayerCodec.encodeCommand(PlayerCommand(pkg, action))
            assertEquals(name, golden.getValue(name), hex(bytes))
            assertEquals(name, PlayerCommand(pkg, action), PlayerCodec.decodeCommand(bytes))
        }
    }

    @Test
    fun pictureCallsMatchRustGoldenBytes() {
        val icon = PlayerCodec.encodeIconRequest(pkg, 0x7F080011)
        assertEquals(golden.getValue("icon_request"), hex(icon))
        assertEquals(pkg to 0x7F080011, PlayerCodec.decodeIconRequest(icon))
        val request = PlayerCodec.encodeArtworkRequest(PlayerCodec.ARTWORK_EDGE)
        assertEquals(golden.getValue("artwork_request"), hex(request))
        assertEquals(1024, PlayerCodec.decodeArtworkRequest(request))
        val art = PlayerCodec.encodeArtwork(PlayerArtwork(0xCAFEF00D.toInt(), jpeg))
        assertEquals(golden.getValue("artwork"), hex(art))
        val back = PlayerCodec.decodeArtwork(art)
        assertEquals(0xCAFEF00D.toInt(), back.id)
        assertArrayEquals(jpeg, back.jpeg)
    }

    /** Rust's "nothing playing" record: `duration_ms: -1`, everything else zero. */
    @Test
    fun nothingPlaying() {
        val bytes = PlayerCodec.encodeState(PlayerState.NONE)
        assertEquals("000000" + "00" + "00".repeat(8) + "ff".repeat(8) + "00".repeat(4 + 3 + 4 + 4 + 1), hex(bytes))
        assertEquals(PlayerState.NONE, PlayerCodec.decodeState(bytes))
    }

    @Test
    fun aNewerPeerMayAddFields() {
        val tail = byteArrayOf(1, 2, 3)
        assertEquals(sample(), PlayerCodec.decodeState(PlayerCodec.encodeState(sample()) + tail))
        val seek = PlayerCommand(pkg, PlayerAction.Seek(1))
        assertEquals(seek, PlayerCodec.decodeCommand(PlayerCodec.encodeCommand(seek) + tail))
        assertEquals(pkg to 5, PlayerCodec.decodeIconRequest(PlayerCodec.encodeIconRequest(pkg, 5) + tail))
        assertEquals(256, PlayerCodec.decodeArtworkRequest(PlayerCodec.encodeArtworkRequest(256) + tail))
    }

    @Test
    fun truncatedInputIsRejected() {
        val state = PlayerCodec.encodeState(sample())
        for (cut in state.indices) {
            assertThrows("state cut at $cut", ProtocolException::class.java) { PlayerCodec.decodeState(state.copyOf(cut)) }
        }
        for (name in listOf("seek", "button", "rate", "speed", "volume")) {
            val bytes = golden.getValue(name).chunked(2).map { it.toInt(16).toByte() }.toByteArray()
            for (cut in bytes.indices) {
                assertThrows("$name cut at $cut", ProtocolException::class.java) { PlayerCodec.decodeCommand(bytes.copyOf(cut)) }
            }
        }
        val icon = PlayerCodec.encodeIconRequest(pkg, 1)
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeIconRequest(icon.copyOf(icon.size - 1)) }
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeArtworkRequest(byteArrayOf(1)) }
    }

    @Test
    fun malformedInputIsRejected() {
        val none = WireWriter().string(pkg, 255).bytes()
        // An unknown command, an unknown rating, a time before the start.
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeCommand(none + 5) }
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeCommand(none + byteArrayOf(2, 3)) }
        val early = WireWriter().string(pkg, 255).u8(0).i64(-1).bytes()
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeCommand(early) }
        assertThrows(ProtocolException::class.java) { PlayerCodec.encodeCommand(PlayerCommand(pkg, PlayerAction.Seek(-1))) }
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeState(PlayerCodec.encodeState(sample().copy(positionMs = -5))) }
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeState(PlayerCodec.encodeState(sample().copy(durationMs = -2))) }
    }

    @Test
    fun oversizedInputIsRejected() {
        val long = "a".repeat(256)
        val longPackage = WireWriter().string(long, 256).u8(0).i64(1).bytes()
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeCommand(longPackage) }
        val longId = WireWriter().string(pkg, 255).u8(1).string(long, 256).bytes()
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeCommand(longId) }
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeIconRequest(WireWriter().string(long, 256).u32(1).bytes()) }
        val seven = sample().copy(buttons = List(7) { PlayerButton("B$it", "", 0) })
        assertThrows(ProtocolException::class.java) { PlayerCodec.encodeState(seven) }
        assertThrows(ProtocolException::class.java) { PlayerCodec.encodeIcon(ByteArray(PlayerCodec.MAX_ICON_BYTES + 1)) }
        assertThrows(ProtocolException::class.java) {
            PlayerCodec.encodeArtwork(PlayerArtwork(1, ByteArray(PlayerCodec.MAX_ARTWORK_BYTES + 1)))
        }
    }

    @Test
    fun picturesMustBeWhatTheySay() {
        assertArrayEquals(png, PlayerCodec.decodeIcon(PlayerCodec.encodeIcon(png)))
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeIcon(PlayerCodec.encodeIcon("GIF8".toByteArray())) }
        assertThrows(ProtocolException::class.java) { PlayerCodec.decodeArtwork(PlayerCodec.encodeArtwork(PlayerArtwork(1, png))) }
    }

    /** A cut label still reads; a cut id or package would name something else. */
    @Test
    fun longLabelsAreCutAndLongIdsDropped() {
        val long = "é".repeat(200)
        val back = PlayerCodec.decodeState(
            PlayerCodec.encodeState(
                sample().copy(
                    packageName = long,
                    buttons = listOf(PlayerButton(long, "gone", 1), PlayerButton("KEPT", long, 2)),
                ),
            ),
        )
        assertEquals("", back.packageName)
        assertEquals(listOf("KEPT"), back.buttons.map { it.id })
        assertEquals("é".repeat(PlayerCodec.MAX_LABEL_LEN / 2), back.buttons.single().label)
    }

    @Test
    fun pushUsesItsOwnTopic() {
        val push = TelemetryPush.Player(sample())
        assertEquals("telemetry.player", push.topic)
        assertEquals(golden.getValue("state"), hex(DeviceCodec.encodePush(push)))
        assertEquals(1 shl 4, Rpc.CAP_PLAYER)
    }

    @Test
    fun textIsRedacted() {
        val button = PlayerAction.Button("LIKE")
        val text = listOf(
            sample(), sample().buttons[0], button, PlayerCommand(pkg, button), PlayerArtwork(1, jpeg), PlayerAction.Seek(95_000),
        ).joinToString()
        for (secret in listOf("example", "LIKE", "Like", "Repeat", "95000")) assertFalse(secret, text.contains(secret))
        assertTrue(text.contains("PlayerState"))
    }
}
