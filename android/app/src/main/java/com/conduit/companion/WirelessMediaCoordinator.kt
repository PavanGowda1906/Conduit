package com.conduit.companion

/** What `CompanionSession` calls for the `media.*` RPCs. */
interface MediaBackend {
    fun cameraStart(owner: Any, config: CameraConfig, sink: MediaSink): ByteArray
    fun cameraUpdate(owner: Any, update: CameraUpdate)
    fun cameraStop(owner: Any)
    fun mirrorStart(owner: Any, config: MirrorConfig, sink: MediaSink): ByteArray
    fun mirrorStop(owner: Any)
    fun input(owner: Any, event: InputEvent)
    fun touch(owner: Any, event: TouchEvent)
    fun scroll(owner: Any, event: ScrollEvent)
    fun key(owner: Any, key: KeyPress)
    fun text(owner: Any, text: String)
    fun edit(owner: Any, action: EditAction)
    fun requestKeyframe(owner: Any, streamId: Int)
    fun sessionClosed(owner: Any)

    object Unavailable : MediaBackend {
        private fun unavailable(): Nothing = throw DeviceException(Rpc.STATUS_UNAVAILABLE, "wireless media unavailable")
        override fun cameraStart(owner: Any, config: CameraConfig, sink: MediaSink): ByteArray = unavailable()
        override fun cameraUpdate(owner: Any, update: CameraUpdate) = unavailable()
        override fun cameraStop(owner: Any) = unavailable()
        override fun mirrorStart(owner: Any, config: MirrorConfig, sink: MediaSink): ByteArray = unavailable()
        override fun mirrorStop(owner: Any) = unavailable()
        override fun input(owner: Any, event: InputEvent) = unavailable()
        override fun touch(owner: Any, event: TouchEvent) = unavailable()
        override fun scroll(owner: Any, event: ScrollEvent) = unavailable()
        override fun key(owner: Any, key: KeyPress) = unavailable()
        override fun text(owner: Any, text: String) = unavailable()
        override fun edit(owner: Any, action: EditAction) = unavailable()
        override fun requestKeyframe(owner: Any, streamId: Int) = unavailable()
        override fun sessionClosed(owner: Any) = Unit
    }
}

/** The session side: sealed media frames and `media.state` pushes. Both return false once closed. */
interface MediaSink {
    fun sendChunk(chunk: EncodedChunk): Boolean
    fun sendState(state: StreamState): Boolean
}

/** Facts a camera streamer reports when it opens a lens. */
data class CameraInfo(val lens: CameraLens, val torchAvailable: Boolean, val maxZoomX100: Int)

/** Handed to a platform streamer; calls for a replaced or stopped stream are ignored. */
interface StreamCallbacks {
    val streamId: Int
    fun frame(flags: Int, ptsUs: Long, width: Int, height: Int, rotation: Int, data: ByteArray)
    fun phase(phase: MediaPhase, reason: StopReason = StopReason.None, camera: CameraInfo? = null)
}

interface CameraStreamPlatform {
    /** Begins asynchronously; progress is reported through [callbacks]. */
    fun start(config: CameraConfig, callbacks: StreamCallbacks)
    fun update(update: CameraUpdate)
    fun requestKeyframe()

    /** The link cannot carry the asked rate right now, or can again ([BitrateGovernor]). */
    fun setBitrate(bps: Int) = Unit

    /**
     * Stops stream [streamId]. R-61: ignored when another stream already took the camera, so a
     * late stop for a replaced stream can never close its successor.
     */
    fun stop(streamId: Int)
}

interface MirrorStreamPlatform {
    /** Asks for screen-capture consent; returns the phase to report right away. */
    fun start(config: MirrorConfig, callbacks: StreamCallbacks): MediaPhase
    fun requestKeyframe()

    /** The link cannot carry the asked rate right now, or can again ([BitrateGovernor]). */
    fun setBitrate(bps: Int) = Unit

    /**
     * Stops stream [streamId]; ignored when another stream already took its place (R-61). Like
     * [suspendForReconnect] it must return at once and report nothing: the coordinator may call
     * both under its lock.
     */
    fun stop(streamId: Int)

    /**
     * The connection went away or stream [streamId] is being restarted, not ended by anyone:
     * capture stops now, but the user's consent stays valid for a few seconds so the same computer
     * can go on ([start]) without a second prompt. [forgetSuspended] ends that early. Ignored when
     * another stream already took its place.
     */
    fun suspendForReconnect(streamId: Int) = stop(streamId)

    /** Ends a suspended capture at once (a stop, unpaired, paused, a new pairing, Wireless Mode off). */
    fun forgetSuspended() = Unit
}

interface InputPlatform {
    /** The opt-in Conduit Input accessibility service is connected. */
    val available: Boolean

    fun dispatch(event: InputEvent): Boolean

    /** Queues a live pointer step; false when it cannot be replayed (service gone). Never blocks. */
    fun touch(event: TouchEvent): Boolean = false

    /** Queues a wheel step; false when it cannot be replayed. Never blocks. */
    fun scroll(event: ScrollEvent): Boolean = false

    /** Types into the focused text field, in order with touches; false when it cannot. */
    fun key(key: KeyPress): Boolean = false

    /** Commits typed text into the focused text field. Never logged. */
    fun text(text: String): Boolean = false

    fun edit(action: EditAction): Boolean = false

    /** The mirror ended: lift any pointer still held. */
    fun release() = Unit
}

/**
 * Pure-JVM owner of the one wireless stream (camera or mirror) a Mac session may run. Starting
 * a new stream replaces the old one; a session that closes stops its stream. Video flows from
 * the platform through a per-stream [MediaSender] (bounded, drop-oldest) into the session.
 * Platform calls run outside the coordinator lock so a streamer that reports synchronously
 * never deadlocks; the one exception is suspending a mirror ([suspendLocked]), which must reach
 * the platform before the next stream's start.
 */
class WirelessMediaCoordinator(
    private val camera: CameraStreamPlatform,
    private val mirror: MirrorStreamPlatform,
    private val input: InputPlatform,
    private val queueFactory: () -> MediaSendQueue = { MediaSendQueue() },
    /** The phone shows its lock screen (Android hides it from capture: the Mac sees black). */
    private val phoneLocked: () -> Boolean = { false },
    private val clockMs: () -> Long = { System.nanoTime() / 1_000_000 },
) : MediaBackend {
    private inner class Active(
        val id: Int,
        val kind: MediaKind,
        val owner: Any,
        val sink: MediaSink,
        bitrateBps: Int,
    ) : StreamCallbacks {
        override val streamId: Int get() = id

        @Volatile
        var phase: MediaPhase = MediaPhase.Starting

        @Volatile
        var cameraInfo: CameraInfo? = null

        val governor = BitrateGovernor(bitrateBps, clockMs)

        /** The computer asked to stop: a mirror must not be kept for a reconnect. Guarded by [lock]. */
        var stopAsked = false

        /** Keeps the pushed phases in order; guards [reported]. */
        private val phaseLock = Any()
        private var reported = false

        /** The phase right after a start, unless the platform already reported a newer one. */
        fun initialPhase(phase: MediaPhase) = synchronized(phaseLock) {
            if (reported || phase == MediaPhase.Stopped || !isCurrent(this)) return@synchronized
            this.phase = phase
            sink.sendState(state(phase, StopReason.None))
        }

        val sender = MediaSender(
            queue = queueFactory(),
            write = { sink.sendChunk(it) },
            onKeyframeNeeded = { requestKeyframeFor(this) },
            onQueued = { queued, dropped -> governor.onFrameQueued(queued, dropped)?.let { setBitrateFor(this, it) } },
        )

        override fun frame(flags: Int, ptsUs: Long, width: Int, height: Int, rotation: Int, data: ByteArray) {
            if (!isCurrent(this) || data.size > MediaWire.MAX_AU_BYTES) return
            sender.offer(EncodedChunk(id, flags, ptsUs, width, height, rotation, data))
        }

        override fun phase(phase: MediaPhase, reason: StopReason, camera: CameraInfo?) {
            if (camera != null) cameraInfo = camera
            if (phase == MediaPhase.Stopped) {
                if (detachIfCurrent(this)) {
                    sender.close()
                    if (kind == MediaKind.Mirror) input.release()
                    sink.sendState(state(MediaPhase.Stopped, reason))
                }
                return
            }
            synchronized(phaseLock) {
                if (!isCurrent(this)) return
                reported = true
                this.phase = phase
                sink.sendState(state(phase, StopReason.None))
            }
        }

        fun state(phase: MediaPhase, reason: StopReason): StreamState {
            val cam = cameraInfo
            return StreamState(
                streamId = id,
                kind = kind,
                phase = phase,
                reason = reason,
                inputAvailable = kind == MediaKind.Mirror && input.available,
                torchAvailable = cam?.torchAvailable == true,
                maxZoomX100 = cam?.maxZoomX100 ?: MediaWire.MIN_ZOOM_X100,
                lens = cam?.lens ?: CameraLens.Back,
                phoneLocked = kind == MediaKind.Mirror && phoneLocked(),
            )
        }
    }

    private val lock = Any()
    private var active: Active? = null
    private var nextId = 1

    private fun isCurrent(a: Active): Boolean = synchronized(lock) { active === a }

    private fun detachIfCurrent(a: Active): Boolean = synchronized(lock) {
        if (active === a) {
            active = null
            true
        } else {
            false
        }
    }

    /** The lock screen came or went: a running mirror tells the Mac, so it can say "unlock". */
    fun lockChanged() {
        val a = synchronized(lock) { active } ?: return
        if (a.kind != MediaKind.Mirror || a.phase == MediaPhase.Stopped) return
        a.sink.sendState(a.state(a.phase, StopReason.None))
    }

    private fun requestKeyframeFor(a: Active) {
        if (!isCurrent(a)) return
        when (a.kind) {
            MediaKind.Camera -> camera.requestKeyframe()
            MediaKind.Mirror -> mirror.requestKeyframe()
        }
    }

    private fun setBitrateFor(a: Active, bps: Int) {
        if (!isCurrent(a)) return
        when (a.kind) {
            MediaKind.Camera -> camera.setBitrate(bps)
            MediaKind.Mirror -> mirror.setBitrate(bps)
        }
    }

    /** Under [lock]: ends a mirror's capture but keeps its consent, unless a stop was asked for. */
    private fun suspendLocked(a: Active) {
        if (a.stopAsked) mirror.stop(a.id) else mirror.suspendForReconnect(a.id)
    }

    /**
     * Swaps in a new stream and returns the one it replaced (stopped outside the lock). A mirror
     * that replaces a mirror goes on with its consent: the same computer reconnected, or wants
     * other settings.
     */
    private fun install(kind: MediaKind, owner: Any, sink: MediaSink, bitrateBps: Int): Pair<Active, Active?> = synchronized(lock) {
        val id = nextId
        nextId = if (nextId == Int.MAX_VALUE) 1 else nextId + 1
        val next = Active(id, kind, owner, sink, bitrateBps)
        val prev = active
        active = next
        if (prev?.kind == MediaKind.Mirror && kind == MediaKind.Mirror) suspendLocked(prev)
        next to prev
    }

    /** [suspended]: the platform already knows ([suspendLocked]). */
    private fun stopPlatform(a: Active, reason: StopReason, notify: Boolean, suspended: Boolean = false) {
        a.sender.close()
        if (!suspended) {
            when (a.kind) {
                MediaKind.Camera -> camera.stop(a.id)
                MediaKind.Mirror -> mirror.stop(a.id)
            }
        }
        // Whoever was mirroring is gone, also when the capture is kept for a reconnect.
        if (a.kind == MediaKind.Mirror) input.release()
        if (notify) a.sink.sendState(a.state(MediaPhase.Stopped, reason))
    }

    override fun cameraStart(owner: Any, config: CameraConfig, sink: MediaSink): ByteArray {
        val (next, prev) = install(MediaKind.Camera, owner, sink, config.bitrateBps)
        prev?.let { stopPlatform(it, StopReason.Replaced, notify = true) }
        next.sender.start()
        next.cameraInfo = CameraInfo(config.lens, torchAvailable = false, maxZoomX100 = MediaWire.MIN_ZOOM_X100)
        sink.sendState(next.state(MediaPhase.Starting, StopReason.None))
        camera.start(config, next)
        return MediaWire.encodeStartReply(next.id, MediaPhase.Starting)
    }

    override fun mirrorStart(owner: Any, config: MirrorConfig, sink: MediaSink): ByteArray {
        val (next, prev) = install(MediaKind.Mirror, owner, sink, config.bitrateBps)
        prev?.let { stopPlatform(it, StopReason.Replaced, notify = true, suspended = it.kind == MediaKind.Mirror) }
        next.sender.start()
        val phase = mirror.start(config, next)
        // The session closed in the middle of this: its stop came before the start and found nothing.
        if (!isCurrent(next)) mirror.stop(next.id)
        next.initialPhase(phase)
        return MediaWire.encodeStartReply(next.id, if (isCurrent(next)) next.phase else MediaPhase.Stopped)
    }

    private fun take(owner: Any, kind: MediaKind): Active? = synchronized(lock) {
        val a = active
        if (a != null && a.owner === owner && a.kind == kind) {
            active = null
            a
        } else {
            null
        }
    }

    override fun cameraStop(owner: Any) {
        take(owner, MediaKind.Camera)?.let { stopPlatform(it, StopReason.StoppedByMac, notify = true) }
    }

    override fun mirrorStop(owner: Any) {
        val mine = take(owner, MediaKind.Mirror)
        if (mine != null) return stopPlatform(mine, StopReason.StoppedByMac, notify = true)
        // Stop after a reconnect: the stream belonged to the connection that dropped. Its capture is
        // either waiting for a restart, which ends now, or that connection is still being closed.
        val waiting = synchronized(lock) {
            val cur = active?.takeIf { it.kind == MediaKind.Mirror }
            cur?.stopAsked = true
            cur == null
        }
        if (waiting) mirror.forgetSuspended()
    }

    override fun cameraUpdate(owner: Any, update: CameraUpdate) {
        val a = synchronized(lock) { active }
        if (a == null || a.owner !== owner || a.kind != MediaKind.Camera) {
            throw DeviceException(Rpc.STATUS_CONFLICT, "no wireless camera stream")
        }
        // A cut in force survives a zoom or torch change; only a new request moves the target.
        camera.update(update.copy(bitrateBps = a.governor.retarget(update.bitrateBps)))
    }

    override fun input(owner: Any, event: InputEvent) {
        requireMirroring(owner)
        if (!input.dispatch(event)) throw DeviceException(Rpc.STATUS_INTERNAL, "gesture rejected")
    }

    override fun touch(owner: Any, event: TouchEvent) {
        requireMirroring(owner)
        if (!input.touch(event)) throw DeviceException(Rpc.STATUS_INTERNAL, "gesture rejected")
    }

    override fun scroll(owner: Any, event: ScrollEvent) {
        requireMirroring(owner)
        if (!input.scroll(event)) throw DeviceException(Rpc.STATUS_INTERNAL, "gesture rejected")
    }

    override fun key(owner: Any, key: KeyPress) {
        requireMirroring(owner)
        if (!input.key(key)) throw DeviceException(Rpc.STATUS_INTERNAL, "key rejected")
    }

    override fun text(owner: Any, text: String) {
        requireMirroring(owner)
        if (!input.text(text)) throw DeviceException(Rpc.STATUS_INTERNAL, "text rejected")
    }

    override fun edit(owner: Any, action: EditAction) {
        requireMirroring(owner)
        if (!input.edit(action)) throw DeviceException(Rpc.STATUS_INTERNAL, "edit rejected")
    }

    /** Input is accepted only from the Mac session that is mirroring the screen right now. */
    private fun requireMirroring(owner: Any) {
        if (!input.available) throw DeviceException(Rpc.STATUS_UNAVAILABLE, "input control is off on the phone")
        val a = synchronized(lock) { active }
        if (a == null || a.owner !== owner || a.kind != MediaKind.Mirror || a.phase != MediaPhase.Streaming) {
            throw DeviceException(Rpc.STATUS_CONFLICT, "not mirroring")
        }
    }

    override fun requestKeyframe(owner: Any, streamId: Int) {
        val a = synchronized(lock) { active }
        if (a == null || a.owner !== owner || a.id != streamId) return
        requestKeyframeFor(a)
    }

    override fun sessionClosed(owner: Any) {
        val a = synchronized(lock) {
            val cur = active
            if (cur != null && cur.owner === owner) {
                active = null
                // Under the lock: this may run while the computer's next connection already starts
                // a mirror, which must find the capture suspended and never be ended by it.
                if (cur.kind == MediaKind.Mirror) suspendLocked(cur)
                cur
            } else {
                null
            }
        }
        a?.let { stopPlatform(it, StopReason.Disconnected, notify = false, suspended = it.kind == MediaKind.Mirror) }
    }

    /** Ends a mirror capture kept for a reconnect; call after closing a session that was revoked. */
    fun forgetSuspendedMirror() = mirror.forgetSuspended()

    /**
     * The phone user tapped "Stop camera" (F-27): ends the camera stream whichever Mac session
     * owns it and tells that Mac. Never touches a mirror stream, so a stale tap is harmless.
     * Returns true when a camera stream was stopped.
     */
    fun stopCameraFromPhone(): Boolean {
        val a = synchronized(lock) {
            val cur = active
            if (cur != null && cur.kind == MediaKind.Camera) {
                active = null
                cur
            } else {
                null
            }
        } ?: return false
        stopPlatform(a, StopReason.StoppedOnPhone, notify = true)
        return true
    }

    /** Stops whatever is running (service shutting down). */
    fun stopAll() {
        val a = synchronized(lock) { active.also { active = null } }
        a?.let { stopPlatform(it, StopReason.Disconnected, notify = true) }
    }

    val activeKind: MediaKind? get() = synchronized(lock) { active?.kind }
}
