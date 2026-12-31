package com.conduit.companion

import java.io.Closeable
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.LinkedBlockingQueue

/**
 * One authenticated connection from the Mac. Pure JVM so it can be unit-tested over a socket pair.
 * [run] blocks until the peer disconnects, a protocol error occurs, or [close] is called.
 *
 * The reader thread answers `PING` itself and hands RPCs, in order, to one worker thread, so a
 * slow call (a file commit, a thumbnail) never delays heartbeats.
 */
class CompanionSession(
    private val input: InputStream,
    private val output: OutputStream,
    /**
     * The authenticated AEAD session for this socket. Production passes the result of the
     * service's own [SessionAuth.accept] (which also learned the role); a test may run the
     * handshake here. Must be a `Control` session: bridge sessions never reach this class.
     */
    private val authenticate: () -> AeadSession,
    private val onAuthenticated: (CompanionSession) -> Unit = {},
    private val backend: NotificationBackend = NotificationBackend.Unavailable,
    private val vfs: VfsBackend = VfsBackend.Unavailable,
    private val device: DeviceBackend = DeviceBackend.Unavailable,
    private val apps: AppsBackend = AppsBackend.Unavailable,
    private val camera: CameraBackend = CameraBackend.Unavailable,
    private val handoff: ScreenshotHandoffBackend = ScreenshotHandoffBackend.Unavailable,
    private val share: ShareBackend = ShareBackend.Unavailable,
    private val media: MediaBackend = MediaBackend.Unavailable,
    /** Built per `sys.hello` call so capabilities and bridge status are always current. */
    private val helloProvider: () -> ByteArray = { ByteArray(0) },
    private val bridge: AdbBridgeBackend = AdbBridgeBackend.Unavailable,
    /** `sys.lan` body (see [LanStatusCodec]); `null` answers 404. */
    private val lanStatus: () -> ByteArray? = { null },
    /** R-52: longest wait for the write lock before the peer counts as dead. */
    writeStallMs: Long = StallBoundedLock.WRITE_STALL_MS,
) : Closeable, MediaSink {
    /**
     * Fair, so a control frame (PONG, RPC response, push) waiting behind a video frame always
     * gets the socket next instead of losing the race to the media sender again and again.
     * R-52: bounded; a stalled writer closes the socket streams and the waiter fails.
     */
    private val writeLock = StallBoundedLock(writeStallMs) {
        runCatching { input.close() }
        runCatching { output.close() }
    }
    /** Bounded by [rpcBudget] (count and bytes), not by capacity: the reader never blocks (F-53). */
    private val rpcQueue = LinkedBlockingQueue<Frame>()
    private val rpcBudget = RpcBudget()
    private val worker = Thread(::rpcLoop, "conduit-rpc").apply { isDaemon = true }

    private class Reply(val status: Int, val parts: List<ByteArray> = emptyList()) {
        constructor(status: Int, body: ByteArray) : this(status, listOf(body))
    }

    @Volatile
    var authenticated = false
        private set

    @Volatile
    private var closed = false

    @Volatile
    private var aead: AeadSession? = null

    fun run() {
        try {
            val session = authenticate()
            writeLock.withLock {
                if (closed) {
                    session.close()
                    return
                }
                aead = session
            }
            authenticated = true
            onAuthenticated(this)
            worker.start()
            while (!closed) {
                val frame = ProtocolCodec.readEncrypted(input, session)
                when (frame.kind) {
                    FrameKind.Ping -> write(Frame(FrameKind.Pong, frame.streamId))
                    // F-53: never block the reader (a PING behind a full queue would go
                    // unanswered and the Mac would drop the link). Over budget, the request is
                    // answered 503 at once; order is kept for everything that was queued.
                    FrameKind.RpcRequest -> if (rpcBudget.tryReserve(frame.payload.size)) {
                        rpcQueue.add(frame)
                    } else {
                        write(Rpc.response(frame.streamId, Rpc.STATUS_UNAVAILABLE))
                    }
                    FrameKind.Pong, FrameKind.Push, FrameKind.RpcResponse -> Unit
                    else -> throw ProtocolException("unexpected ${frame.kind} after handshake")
                }
            }
        } finally {
            authenticated = false
            close()
        }
    }

    /** Thread-safe; silently dropped unless the session is authenticated. */
    fun sendPush(topic: String, body: ByteArray = ByteArray(0)): Boolean {
        if (!authenticated || closed) return false
        return try {
            write(Rpc.push(topic, body))
            true
        } catch (_: java.io.IOException) {
            false
        }
    }

    /** Live telemetry push; thread-safe, dropped unless authenticated. Media pushes never carry artwork. */
    fun pushTelemetry(event: TelemetryPush): Boolean = sendPush(event.topic, DeviceCodec.encodePush(event))

    /** Live notification push; thread-safe, dropped unless authenticated. */
    fun pushNotification(event: NotificationEvent): Boolean =
        sendPush(event.topic, NotificationCodec.encodeEvent(event))

    /** `camera.orientation` push; thread-safe, dropped unless authenticated. */
    fun pushOrientation(event: OrientationEvent): Boolean =
        sendPush(AppsCameraCodec.TOPIC_ORIENTATION, AppsCameraCodec.encodeOrientation(event))

    /** `handoff.screenshot` push; thread-safe, dropped unless authenticated. */
    fun pushScreenshot(event: ScreenshotEvent): Boolean =
        sendPush(HandoffCodec.TOPIC_SCREENSHOT, HandoffCodec.encodeEvent(event))

    /** Seals one H.264 access unit as a `Media` frame (header and bytes as separate AEAD parts). */
    override fun sendChunk(chunk: EncodedChunk): Boolean {
        if (!authenticated || closed) return false
        val session = aead ?: return false
        val header = MediaWire.header(
            chunk.streamId, chunk.flags, chunk.ptsUs, chunk.width, chunk.height, chunk.rotation, chunk.data.size,
        )
        return try {
            writeLock.withLock {
                if (closed) return false
                ProtocolCodec.writeEncryptedParts(
                    output, session, FrameKind.Media, chunk.streamId.toLong() and 0xFFFFFFFFL, listOf(header, chunk.data),
                )
            }
            true
        } catch (_: IOException) {
            false
        } catch (_: IllegalStateException) {
            false
        }
    }

    /** `media.state` push; thread-safe, false unless authenticated. */
    override fun sendState(state: StreamState): Boolean = sendPush(MediaWire.TOPIC_STATE, MediaWire.encodeState(state))

    /** `handoff.share` push (share sheet / clipboard); thread-safe, false unless authenticated. */
    fun pushShare(event: ShareEvent): Boolean = sendPush(ShareCodec.TOPIC_SHARE, ShareCodec.encodeEvent(event))

    override fun close() {
        closed = true
        // Stops the orientation listener if this session was the one watching.
        runCatching { camera.unwatch(this) }
        // Turns off a flashlight this session switched on.
        runCatching { camera.releaseTorch(this) }
        // Stops the screenshot observer if this session was the one watching.
        runCatching { handoff.sessionClosed(this) }
        // Stops a wireless camera / mirror stream this session started.
        runCatching { media.sessionClosed(this) }
        // Close the streams first: a writer blocked on a stalled socket fails fast and releases
        // the write lock, so tearing down never waits on the network.
        runCatching { input.close() }
        runCatching { output.close() }
        writeLock.withLockOrForce {
            runCatching { aead?.close() }
            aead = null
        }
        worker.interrupt()
        rpcQueue.clear()
        // Staged uploads of this session are discarded.
        runCatching { vfs.close() }
    }

    /**
     * close() may have run while a start was in flight, after its own sessionClosed calls: stop
     * what the start just installed so no stream or observer outlives this session (F-16).
     */
    private fun stopStreamsIfClosed() {
        if (!closed) return
        runCatching { media.sessionClosed(this) }
        runCatching { handoff.sessionClosed(this) }
    }

    private fun rpcLoop() {
        while (!closed) {
            val frame = try {
                rpcQueue.take().also { rpcBudget.release(it.payload.size) }
            } catch (_: InterruptedException) {
                return
            }
            try {
                handleRpc(frame)
            } catch (_: IOException) {
                close()
                return
            } catch (_: InterruptedException) {
                // close() interrupts this worker; a blocking call (e.g. a mirror tap's dispatch)
                // must end the loop, not escape the thread and kill the process (F-15).
                Thread.currentThread().interrupt()
                return
            }
        }
    }

    private fun handleRpc(frame: Frame) {
        val req = try {
            Rpc.parseRequest(frame)
        } catch (_: ProtocolException) {
            write(Rpc.response(frame.streamId, Rpc.STATUS_BAD_REQUEST))
            return
        }
        val reply = try {
            dispatch(req)
        } catch (e: VfsException) {
            Reply(e.status)
        } catch (e: DeviceException) {
            Reply(e.status, e.body)
        } catch (_: ProtocolException) {
            Reply(Rpc.STATUS_BAD_REQUEST)
        } catch (_: RuntimeException) {
            // e.g. SecurityException when the listener is revoked mid-call
            Reply(Rpc.STATUS_INTERNAL)
        } catch (e: LinkageError) {
            // A call this Android version or brand does not have: this request fails, not the app.
            runCatching { android.util.Log.e("ConduitSession", "${req.method}: ${e.javaClass.simpleName}") }
            Reply(Rpc.STATUS_INTERNAL)
        }
        val status = ByteBuffer.allocate(2).order(ByteOrder.LITTLE_ENDIAN).putShort(reply.status.toShort()).array()
        val session = aead ?: return
        writeLock.withLock {
            ProtocolCodec.writeEncryptedParts(
                output, session, FrameKind.RpcResponse, req.id, listOf(status) + reply.parts,
            )
        }
    }

    private fun dispatch(req: Rpc.Request): Reply = when (req.method) {
        Rpc.METHOD_SYS_HELLO -> Reply(Rpc.STATUS_OK, helloProvider())
        AdbBridgeWire.METHOD_SET_ENABLED ->
            Reply(Rpc.STATUS_OK, AdbBridgeWire.encodeStatus(bridge.setEnabled(AdbBridgeWire.decodeSetEnabled(req.body))))
        AdbBridgeWire.METHOD_ARM ->
            Reply(Rpc.STATUS_OK, AdbBridgeWire.encodeStatus(bridge.arm(AdbBridgeWire.decodeArm(req.body))))
        AdbBridgeWire.METHOD_DISARM -> {
            if (req.body.isNotEmpty()) throw ProtocolException("unexpected body")
            Reply(Rpc.STATUS_OK, AdbBridgeWire.encodeStatus(bridge.disarm()))
        }
        NotificationCodec.METHOD_LIST -> Reply(Rpc.STATUS_OK, NotificationCodec.encodeSnapshot(backend.snapshot()))
        NotificationCodec.METHOD_REPLY -> {
            val (key, text) = NotificationCodec.decodeReplyRequest(req.body)
            Reply(backend.reply(key, text))
        }
        NotificationCodec.METHOD_ACTION -> {
            val (key, index) = NotificationCodec.decodeActionRequest(req.body)
            Reply(backend.action(key, index))
        }
        NotificationCodec.METHOD_DISMISS -> Reply(backend.dismiss(NotificationCodec.decodeKeyRequest(req.body)))
        NotificationCodec.METHOD_OPEN -> Reply(backend.open(NotificationCodec.decodeKeyRequest(req.body)))
        NotificationCodec.METHOD_PICTURE ->
            backend.picture(NotificationCodec.decodeKeyRequest(req.body))
                ?.takeIf { AppsCameraCodec.isPng(it) && it.size <= NotificationCodec.MAX_PICTURE_LEN }
                ?.let { Reply(Rpc.STATUS_OK, it) } ?: Reply(Rpc.STATUS_NOT_FOUND)
        NotificationCodec.METHOD_CLEAR -> {
            if (req.body.isNotEmpty()) throw ProtocolException("unexpected body")
            Reply(backend.clearAll())
        }
        NotificationCodec.METHOD_PERMISSIONS -> Reply(Rpc.STATUS_OK, NotificationCodec.encodePermissions(backend.permissions()))
        LanStatusCodec.METHOD -> {
            if (req.body.isNotEmpty()) throw ProtocolException("unexpected body")
            lanStatus()?.let { Reply(Rpc.STATUS_OK, it) } ?: Reply(Rpc.STATUS_NOT_FOUND)
        }
        // Remote PC: the computer's status and shared-screen frames (remotepc/RemotePcLink.kt).
        com.conduit.companion.remotepc.RemotePcWire.METHOD_STATUS,
        com.conduit.companion.remotepc.RemotePcWire.METHOD_FRAME ->
            Reply(com.conduit.companion.remotepc.RemotePcLink.onRpc(req.method, req.body))
        SurfacesWire.METHOD_STATE -> Reply(SurfacesLink.shared.onState(this, req.body))
        else -> dispatchDevice(req)
    }

    private fun dispatchDevice(req: Rpc.Request): Reply {
        val b = req.body
        return when (req.method) {
            MediaWire.METHOD_CAMERA_START -> {
                val reply = media.cameraStart(this, MediaWire.decodeCameraConfig(b), this)
                stopStreamsIfClosed()
                Reply(Rpc.STATUS_OK, reply)
            }
            MediaWire.METHOD_CAMERA_UPDATE -> {
                media.cameraUpdate(this, MediaWire.decodeCameraUpdate(b))
                Reply(Rpc.STATUS_OK)
            }
            MediaWire.METHOD_CAMERA_STOP -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                media.cameraStop(this)
                Reply(Rpc.STATUS_OK)
            }
            MediaWire.METHOD_MIRROR_START -> {
                val reply = media.mirrorStart(this, MediaWire.decodeMirrorConfig(b), this)
                stopStreamsIfClosed()
                Reply(Rpc.STATUS_OK, reply)
            }
            MediaWire.METHOD_MIRROR_STOP -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                media.mirrorStop(this)
                Reply(Rpc.STATUS_OK)
            }
            MediaWire.METHOD_INPUT -> {
                media.input(this, MediaWire.decodeInput(b))
                Reply(Rpc.STATUS_OK)
            }
            MediaWire.METHOD_TOUCH -> {
                media.touch(this, MediaWire.decodeTouch(b))
                Reply(Rpc.STATUS_OK)
            }
            MediaWire.METHOD_SCROLL -> {
                media.scroll(this, MediaWire.decodeScroll(b))
                Reply(Rpc.STATUS_OK)
            }
            MediaWire.METHOD_KEY -> {
                media.key(this, MediaWire.decodeKey(b))
                Reply(Rpc.STATUS_OK)
            }
            MediaWire.METHOD_TEXT -> {
                media.text(this, MediaWire.decodeText(b))
                Reply(Rpc.STATUS_OK)
            }
            MediaWire.METHOD_EDIT -> {
                media.edit(this, MediaWire.decodeEdit(b))
                Reply(Rpc.STATUS_OK)
            }
            // Surface-encoder timestamps are CLOCK_MONOTONIC: the same clock, in µs.
            MediaWire.METHOD_CLOCK -> Reply(Rpc.STATUS_OK, MediaWire.encodeClock(System.nanoTime() / 1000))
            MediaWire.METHOD_REQUEST_KEYFRAME -> {
                media.requestKeyframe(this, MediaWire.decodeStreamId(b))
                Reply(Rpc.STATUS_OK)
            }
            ShareCodec.METHOD_READ_SHARED -> ShareCodec.decodeReadShared(b).let {
                Reply(Rpc.STATUS_OK, share.readShared(it.shareId, it.index, it.offset, it.length))
            }
            ShareCodec.METHOD_RELEASE_SHARED -> {
                share.releaseShared(ShareCodec.decodeReleaseShared(b))
                Reply(Rpc.STATUS_OK)
            }
            ShareCodec.METHOD_OPEN_URL -> {
                share.openUrl(ShareCodec.decodeOpenUrl(b))
                Reply(Rpc.STATUS_OK)
            }
            ShareCodec.METHOD_OPEN_FILE -> {
                share.openFile(ShareCodec.decodeOpenFile(b))
                Reply(Rpc.STATUS_OK)
            }
            HandoffCodec.METHOD_SET_SCREENSHOT_WATCH -> {
                val enabled = HandoffCodec.decodeWatchRequest(b)
                handoff.setScreenshotWatch(this, enabled)
                if (enabled) stopStreamsIfClosed()
                Reply(Rpc.STATUS_OK)
            }
            DeviceCodec.METHOD_CLIP_SET_TEXT -> {
                device.setClipText(DeviceCodec.decodeClipText(b))
                Reply(Rpc.STATUS_OK)
            }
            DeviceCodec.METHOD_CLIP_GET_TEXT -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                Reply(Rpc.STATUS_OK, DeviceCodec.encodeClipText(device.getClipText()))
            }
            DeviceCodec.METHOD_CLIP_SET_IMAGE -> DeviceCodec.decodeClipImage(b).let {
                device.setClipImage(it.mime, it.bytes)
                Reply(Rpc.STATUS_OK)
            }
            DeviceCodec.METHOD_CLIP_GET_IMAGE -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                Reply(Rpc.STATUS_OK, DeviceCodec.encodeClipImage(device.getClipImage()))
            }
            DeviceCodec.METHOD_TELEMETRY_GET ->
                Reply(Rpc.STATUS_OK, DeviceCodec.encodeSnapshot(device.telemetry(DeviceCodec.decodeBoolBody(b))))
            DeviceCodec.METHOD_MEDIA_CONTROL -> {
                device.mediaControl(DeviceCodec.decodeActionBody(b))
                Reply(Rpc.STATUS_OK)
            }
            PlayerCodec.METHOD_GET -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                Reply(Rpc.STATUS_OK, PlayerCodec.encodeState(device.player()))
            }
            PlayerCodec.METHOD_COMMAND -> {
                device.playerCommand(PlayerCodec.decodeCommand(b))
                Reply(Rpc.STATUS_OK)
            }
            PlayerCodec.METHOD_ICON -> PlayerCodec.decodeIconRequest(b).let { (packageName, icon) ->
                Reply(Rpc.STATUS_OK, PlayerCodec.encodeIcon(device.playerIcon(packageName, icon)))
            }
            PlayerCodec.METHOD_ARTWORK ->
                Reply(Rpc.STATUS_OK, PlayerCodec.encodeArtwork(device.playerArtwork(PlayerCodec.decodeArtworkRequest(b))))
            DeviceCodec.METHOD_CALL_CONTROL -> {
                device.callControl(DeviceCodec.decodeActionBody(b))
                Reply(Rpc.STATUS_OK)
            }
            CallCodec.METHOD_CONTROLS -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                Reply(Rpc.STATUS_OK, CallCodec.encodeControls(device.callControls()))
            }
            CallCodec.METHOD_COMMAND -> {
                device.callCommand(CallCodec.decodeCommand(b))
                Reply(Rpc.STATUS_OK)
            }
            ContactsCodec.METHOD_FIND -> ContactsCodec.decodeQuery(b).let { (text, limit) ->
                Reply(Rpc.STATUS_OK, ContactsCodec.encodeFound(device.findContacts(text, limit)))
            }
            DeviceCodec.METHOD_RING_START -> {
                device.ringStart(DeviceCodec.decodeRingStart(b))
                Reply(Rpc.STATUS_OK)
            }
            DeviceCodec.METHOD_RING_STOP -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                device.ringStop()
                Reply(Rpc.STATUS_OK)
            }
            DeviceCodec.METHOD_THEME_GET -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                Reply(Rpc.STATUS_OK, DeviceCodec.encodeTheme(device.theme()))
            }
            DeviceCodec.METHOD_THEME_SET -> {
                device.setMacTheme(DeviceCodec.decodeMacTheme(b))
                Reply(Rpc.STATUS_OK)
            }
            else -> dispatchAppsCamera(req)
        }
    }

    private fun dispatchAppsCamera(req: Rpc.Request): Reply {
        val b = req.body
        return when (req.method) {
            AppsCameraCodec.METHOD_APPS_LIST ->
                Reply(Rpc.STATUS_OK, AppsCameraCodec.encodeAppList(AppCatalog.sortAndCap(apps.list(AppsCameraCodec.decodeListRequest(b)))))
            AppsCameraCodec.METHOD_APPS_ICONS ->
                Reply(Rpc.STATUS_OK, AppsCameraCodec.encodeIcons(apps.icons(AppsCameraCodec.decodeIconsRequest(b))))
            AppsCameraCodec.METHOD_CAMERA_SENSORS -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                Reply(Rpc.STATUS_OK, AppsCameraCodec.encodeSensors(camera.sensors()))
            }
            AppsCameraCodec.METHOD_CAMERA_TORCH -> {
                if (closed) return Reply(Rpc.STATUS_UNAVAILABLE)
                val state = camera.torch(this, AppsCameraCodec.decodeTorchAction(b))
                // close() may have raced: never leave a torch on for a dead session.
                if (closed) camera.releaseTorch(this)
                Reply(Rpc.STATUS_OK, AppsCameraCodec.encodeTorch(state))
            }
            AppsCameraCodec.METHOD_CAMERA_WATCH -> if (AppsCameraCodec.decodeWatchRequest(b)) {
                if (closed) return Reply(Rpc.STATUS_UNAVAILABLE)
                val now = camera.watch(this) { pushOrientation(it) }
                // close() may have raced with watch(): never leave a listener behind for a dead session.
                if (closed) camera.unwatch(this)
                Reply(Rpc.STATUS_OK, AppsCameraCodec.encodeOrientation(now))
            } else {
                camera.unwatch(this)
                Reply(Rpc.STATUS_OK)
            }
            else -> dispatchVfs(req)
        }
    }

    private fun dispatchVfs(req: Rpc.Request): Reply {
        val b = req.body
        return when (req.method) {
            VfsCodec.METHOD_LIST -> VfsCodec.decodeList(b).let {
                Reply(Rpc.STATUS_OK, VfsCodec.encodeListPage(vfs.list(it.path, it.offset, it.limit)))
            }
            VfsCodec.METHOD_STAT -> Reply(Rpc.STATUS_OK, VfsCodec.encodeEntry(vfs.stat(VfsCodec.decodePath(b))))
            VfsCodec.METHOD_READ -> VfsCodec.decodeRead(b).let {
                val chunk = vfs.read(it.path, it.offset, it.length)
                Reply(Rpc.STATUS_OK, listOf(VfsCodec.encodeReadHeader(chunk), chunk.data))
            }
            VfsCodec.METHOD_WRITE_OPEN -> VfsCodec.decodeWriteOpen(b).let {
                Reply(Rpc.STATUS_OK, VfsCodec.encodeWriteId(vfs.writeOpen(it.path, it.expectedSize, it.overwrite)))
            }
            VfsCodec.METHOD_WRITE_CHUNK -> VfsCodec.decodeWriteChunk(b).let {
                vfs.writeChunk(it.writeId, it.offset, it.data)
                Reply(Rpc.STATUS_OK)
            }
            VfsCodec.METHOD_WRITE_COMMIT ->
                Reply(Rpc.STATUS_OK, VfsCodec.encodeEntry(vfs.writeCommit(VfsCodec.decodeWriteId(b))))
            VfsCodec.METHOD_WRITE_ABORT -> {
                vfs.writeAbort(VfsCodec.decodeWriteId(b))
                Reply(Rpc.STATUS_OK)
            }
            VfsCodec.METHOD_MKDIR -> {
                vfs.mkdir(VfsCodec.decodePath(b))
                Reply(Rpc.STATUS_OK)
            }
            VfsCodec.METHOD_RENAME -> VfsCodec.decodeRename(b).let {
                vfs.rename(it.from, it.to, it.overwrite)
                Reply(Rpc.STATUS_OK)
            }
            VfsCodec.METHOD_DELETE -> VfsCodec.decodeDelete(b).let {
                vfs.delete(it.path, it.recursive)
                Reply(Rpc.STATUS_OK)
            }
            VfsCodec.METHOD_STORAGE_SUMMARY -> {
                if (b.isNotEmpty()) throw ProtocolException("unexpected body")
                Reply(Rpc.STATUS_OK, VfsCodec.encodeStorage(vfs.storageSummary()))
            }
            VfsCodec.METHOD_MEDIA_QUERY -> VfsCodec.decodeMediaQuery(b).let {
                Reply(Rpc.STATUS_OK, VfsCodec.encodeMediaPage(vfs.mediaQuery(it.category, it.search, it.offset, it.limit)))
            }
            VfsCodec.METHOD_MEDIA_THUMB -> VfsCodec.decodeThumb(b).let {
                Reply(Rpc.STATUS_OK, VfsCodec.encodeThumbnail(vfs.mediaThumb(it.path, it.maxPx)))
            }
            VfsCodec.METHOD_SEARCH -> VfsCodec.decodeSearch(b).let {
                Reply(Rpc.STATUS_OK, VfsCodec.encodeListPage(vfs.search(it.root, it.query, it.limit)))
            }
            else -> Reply(Rpc.STATUS_NOT_FOUND)
        }
    }

    private fun write(frame: Frame) {
        val session = aead ?: throw ProtocolException("session is not authenticated")
        writeLock.withLock { ProtocolCodec.writeEncrypted(output, session, frame) }
    }

}

/**
 * F-53: what the RPC worker may have queued: at most [maxFrames] requests and [maxBytes] of
 * payload. One request is always admitted into an empty queue, whatever its size, so a single
 * large call can never be refused. Thread-safe.
 */
internal class RpcBudget(
    private val maxFrames: Int = MAX_FRAMES,
    private val maxBytes: Long = MAX_BYTES,
) {
    private var frames = 0
    private var bytes = 0L

    @Synchronized
    fun tryReserve(size: Int): Boolean {
        if (frames > 0 && (frames >= maxFrames || bytes + size > maxBytes)) return false
        frames += 1
        bytes += size
        return true
    }

    @Synchronized
    fun release(size: Int) {
        frames = (frames - 1).coerceAtLeast(0)
        bytes = (bytes - size).coerceAtLeast(0)
    }

    companion object {
        const val MAX_FRAMES = 64
        const val MAX_BYTES = 16L * 1024 * 1024
    }
}
