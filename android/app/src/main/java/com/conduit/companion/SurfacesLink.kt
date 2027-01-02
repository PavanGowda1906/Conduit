package com.conduit.companion

import java.lang.ref.WeakReference
import java.util.concurrent.Executor
import java.util.concurrent.Executors

/** Something of this phone the computer can show. */
enum class PhoneSurface(val code: Int) {
    Mirror(1), PcMode(2), Camera(3);

    internal val bit get() = 1 shl (code - 1)
}

/** Wire format of Rust `conduit_protocol::surfaces` (the same golden bytes are in both tests). */
object SurfacesWire {
    const val METHOD_STATE = "surfaces.state"
    const val TOPIC_REQUEST = "surfaces.request"
    const val TOPIC_LENS = "surfaces.lens"
    const val MAX_WHY_LEN = 256

    data class State(
        /** What the computer could start now. */
        val can: Set<PhoneSurface>,
        /** What is open there, or opening. */
        val running: Set<PhoneSurface>,
        /** The computer's words on why something cannot start now. */
        val why: String,
        /** The running camera's; null when it cannot be switched now, or the computer does not say. */
        val lens: CameraLens? = null,
    )

    /** Bits this version does not know and trailing bytes come from a newer computer. */
    fun decodeState(body: ByteArray): State {
        val r = WireReader(body)
        return State(surfaces(r.u8()), surfaces(r.u8()), r.string(MAX_WHY_LEN), if (r.hasRemaining()) lens(r.u8()) else null)
    }

    private fun surfaces(bits: Int) = PhoneSurface.entries.filterTo(LinkedHashSet()) { bits and it.bit != 0 }

    /** 0: not now. */
    private fun lens(code: Int) = CameraLens.entries.firstOrNull { it.code + 1 == code }

    fun encodeLens(lens: CameraLens): ByteArray = WireWriter(1).u8(lens.code + 1).bytes()

    fun encodeRequest(surface: PhoneSurface, on: Boolean): ByteArray = WireWriter(2).u8(surface.code).bool(on).bytes()
}

/**
 * What the computer shows of this phone, and asking it to start or stop. The computer says what runs
 * whenever that changes; it belongs to the session it came with, so another computer's never shows.
 */
class SurfacesLink(
    private val session: () -> CompanionSession?,
    private val executor: Executor,
    private val send: (topic: String, body: ByteArray) -> Unit,
) {
    private class Held(val from: WeakReference<CompanionSession>, val state: SurfacesWire.State)

    @Volatile
    private var held: Held? = null

    /** Null until the computer said it: not connected, or its Conduit is too old. */
    val state: SurfacesWire.State?
        get() {
            val h = held ?: return null
            val now = session() ?: return h.state // a short gap: the next session says it again
            return h.state.takeIf { h.from.get() === now }
        }

    /** The computer's `surfaces.state`; returns the status to answer with. */
    fun onState(from: CompanionSession, body: ByteArray): Int {
        val next = try {
            SurfacesWire.decodeState(body)
        } catch (_: ProtocolException) {
            return Rpc.STATUS_BAD_REQUEST
        }
        val before = state
        held = Held(WeakReference(from), next)
        if (before != next) CompanionLiveState.changed()
        return Rpc.STATUS_OK
    }

    /** Asks for [surface] to be open or closed there. Safe on the main thread. */
    fun request(surface: PhoneSurface, on: Boolean) =
        executor.execute { send(SurfacesWire.TOPIC_REQUEST, SurfacesWire.encodeRequest(surface, on)) }

    /** Asks for the camera that is shown there to be the one with [lens]. Safe on the main thread. */
    fun request(lens: CameraLens) = executor.execute { send(SurfacesWire.TOPIC_LENS, SurfacesWire.encodeLens(lens)) }

    companion object {
        val shared = SurfacesLink(
            session = { SessionRegistry.shared.current },
            executor = Executors.newSingleThreadExecutor { r -> Thread(r, "conduit-surfaces").apply { isDaemon = true } },
            send = { topic, body -> SessionRegistry.shared.current?.sendPush(topic, body) },
        )
    }
}
