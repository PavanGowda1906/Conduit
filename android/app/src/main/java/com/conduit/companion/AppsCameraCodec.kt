package com.conduit.companion

/*
 * Pure-JVM app catalog / launcher icon / camera orientation models and wire codec, byte-compatible
 * with Rust `conduit-protocol::apps_camera`, plus the pure helpers the Android bridges use
 * (catalog ordering, sensor fallback, orientation hysteresis).
 */

data class AppEntry(
    val packageName: String,
    val label: String,
    val versionName: String,
    val isSystem: Boolean,
    val lastUpdateMs: Long,
    /** `ApplicationInfo.category` (-1 = undefined); sent in the list's trailing extension. */
    val category: Int = CATEGORY_UNDEFINED,
) {
    companion object {
        const val CATEGORY_UNDEFINED = -1
    }
}

class AppIcon(val packageName: String, val png: ByteArray) {
    override fun equals(other: Any?) = other is AppIcon && packageName == other.packageName && png.contentEquals(other.png)
    override fun hashCode() = packageName.hashCode() * 31 + png.contentHashCode()
    override fun toString() = "AppIcon($packageName, len=${png.size})"
}

data class CameraSensorInfo(
    val backOrientation: Int,
    val frontOrientation: Int,
    val hasBack: Boolean,
    val hasFront: Boolean,
)

/** [physicalDeg] is the snapped physical rotation (clockwise from natural); [displayRotation] is `Display.getRotation()`. */
data class OrientationEvent(val physicalDeg: Int, val displayRotation: Int)

/** `camera.torch` request: switch the flashlight off, on, or only read it. */
enum class TorchAction(val code: Int) {
    Off(0), On(1), Query(2);

    companion object {
        fun fromCode(code: Int): TorchAction =
            entries.firstOrNull { it.code == code } ?: throw ProtocolException("unknown torch action")
    }
}

/** [available]: the back lens has a flash unit usable as a torch. */
data class TorchState(val available: Boolean, val on: Boolean)

/** Launchable apps and their launcher icons. */
interface AppsBackend {
    /** Sorted by label, at most [AppsCameraCodec.MAX_APPS]. */
    fun list(includeSystem: Boolean): List<AppEntry>

    /** Icons for the packages that resolve; missing or unreadable ones are skipped. */
    fun icons(packages: List<String>): List<AppIcon>

    object Unavailable : AppsBackend {
        override fun list(includeSystem: Boolean): List<AppEntry> = throw DeviceException(Rpc.STATUS_UNAVAILABLE, "unavailable")
        override fun icons(packages: List<String>): List<AppIcon> = throw DeviceException(Rpc.STATUS_UNAVAILABLE, "unavailable")
    }
}

/**
 * Camera sensor facts and the physical-orientation listener. The listener runs only while some
 * [owner] (a Mac session) watches; [unwatch] is a no-op unless [owner] is the current watcher, so a
 * stale session closing late can never stop a newer session's watch.
 */
interface CameraBackend {
    fun sensors(): CameraSensorInfo

    /** Starts (or takes over) watching and returns the current orientation. [onChange] runs off the main thread. */
    fun watch(owner: Any, onChange: (OrientationEvent) -> Unit): OrientationEvent

    fun unwatch(owner: Any)

    /**
     * The flashlight without a camera session (`CameraManager.setTorchMode`). Throws
     * [DeviceException] `409` while an app holds the camera, `503` without a flash unit. A torch
     * [owner] switched on is switched off again by [releaseTorch] when that session closes.
     */
    fun torch(owner: Any, action: TorchAction): TorchState =
        throw DeviceException(Rpc.STATUS_UNAVAILABLE, "unavailable")

    /** Turns the torch off if [owner] is the session that turned it on. */
    fun releaseTorch(owner: Any) = Unit

    object Unavailable : CameraBackend {
        override fun sensors(): CameraSensorInfo = throw DeviceException(Rpc.STATUS_UNAVAILABLE, "unavailable")
        override fun watch(owner: Any, onChange: (OrientationEvent) -> Unit): OrientationEvent =
            throw DeviceException(Rpc.STATUS_UNAVAILABLE, "unavailable")
        override fun unwatch(owner: Any) = Unit
    }
}

/** Android package-name grammar; same rule as Rust `is_valid_package` and the Mac's launcher. */
object PackageNames {
    fun isValid(name: String): Boolean {
        if (name.isEmpty() || name.length > AppsCameraCodec.MAX_PACKAGE_LEN) return false
        val segments = name.split('.')
        if (segments.size < 2) return false
        return segments.all { seg ->
            seg.isNotEmpty() && seg[0].isAsciiLetter() && seg.all { it.isAsciiLetter() || it in '0'..'9' || it == '_' }
        }
    }

    private fun Char.isAsciiLetter() = this in 'a'..'z' || this in 'A'..'Z'
}

object AppCatalog {
    /** Case-insensitive by label (then package, for a stable order), capped at 1024. */
    fun sortAndCap(apps: List<AppEntry>): List<AppEntry> =
        apps.sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER, AppEntry::label).thenBy(AppEntry::packageName))
            .take(AppsCameraCodec.MAX_APPS)
}

object CameraSensorResolver {
    /** `CameraCharacteristics.LENS_FACING_*`. */
    const val FACING_FRONT = 0
    const val FACING_BACK = 1
    const val DEFAULT_BACK = 90
    const val DEFAULT_FRONT = 270

    /**
     * First back and first front camera of `(LENS_FACING, SENSOR_ORIENTATION)` pairs. A missing
     * lens or a value that is not 0/90/180/270 falls back to the usual phone mounting (back 90,
     * front 270), so the Mac can still compute an orientation.
     */
    fun resolve(cameras: List<Pair<Int?, Int?>>): CameraSensorInfo {
        val back = cameras.firstOrNull { it.first == FACING_BACK }
        val front = cameras.firstOrNull { it.first == FACING_FRONT }
        return CameraSensorInfo(
            backOrientation = valid(back?.second) ?: DEFAULT_BACK,
            frontOrientation = valid(front?.second) ?: DEFAULT_FRONT,
            hasBack = back != null,
            hasFront = front != null,
        )
    }

    private fun valid(deg: Int?): Int? = deg?.takeIf { it in 0..270 && it % 90 == 0 }
}

/**
 * Snaps raw `OrientationEventListener` degrees to quadrants with a deadband around the diagonals
 * (45/135/225/315): a new quadrant is only taken once the reading is within `45 - deadband` degrees
 * of its centre, so holding the phone near a diagonal never bounces the camera back and forth.
 * Not thread-safe; callers synchronize.
 */
class OrientationHysteresis(private val deadbandDeg: Int = 20) {
    init {
        require(deadbandDeg in 0..44)
    }

    var quadrant: Int? = null
        private set

    /** Seeds the current quadrant (e.g. from the display rotation) when no reading arrived yet. */
    fun seed(q: Int) {
        if (quadrant == null) quadrant = snap(q)
    }

    fun reset() {
        quadrant = null
    }

    /**
     * Feeds one reading. Returns the new quadrant when an established quadrant changes; `null` for
     * no change, for readings in the deadband, for [UNKNOWN] (phone flat) and for the very first
     * reading, which only establishes the quadrant.
     */
    fun offer(rawDeg: Int): Int? {
        if (rawDeg < 0) return null
        val deg = rawDeg % 360
        val nearest = snap(deg)
        val current = quadrant
        if (current == null) {
            quadrant = nearest
            return null
        }
        if (nearest == current) return null
        if (distance(deg, nearest) > 45 - deadbandDeg) return null
        quadrant = nearest
        return nearest
    }

    companion object {
        /** `OrientationEventListener.ORIENTATION_UNKNOWN`. */
        const val UNKNOWN = -1

        fun snap(deg: Int): Int = ((((deg % 360) + 360) % 360 + 45) / 90 % 4) * 90

        private fun distance(a: Int, b: Int): Int {
            val d = Math.floorMod(a - b, 360)
            return minOf(d, 360 - d)
        }

        /**
         * Physical rotation implied by `Display.getRotation()` (`ROTATION_90` is the phone turned
         * counter-clockwise, i.e. 270 degrees clockwise). Only meaningful with Auto-Rotate on.
         */
        fun fromDisplayRotation(rotation: Int): Int = Math.floorMod(360 - (rotation and 3) * 90, 360)
    }
}

object AppsCameraCodec {
    const val METHOD_APPS_LIST = "apps.list"
    const val METHOD_APPS_ICONS = "apps.icons"
    const val METHOD_CAMERA_SENSORS = "camera.sensors"
    const val METHOD_CAMERA_WATCH = "camera.watch_orientation"
    const val METHOD_CAMERA_TORCH = "camera.torch"
    const val TOPIC_ORIENTATION = "camera.orientation"

    const val MAX_APPS = 1024
    const val MAX_ICON_PACKAGES = 64
    const val MAX_ICON_BYTES = 128 * 1024
    const val MAX_PACKAGE_LEN = 255
    const val MAX_LABEL_LEN = 256
    const val MAX_VERSION_NAME_LEN = 128

    /** Total icon bytes per answer, so 64 large icons can never exceed the frame limit. */
    const val MAX_ICONS_BODY_BYTES = 8 * 1024 * 1024

    private val PNG_MAGIC = byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A)

    fun isPng(bytes: ByteArray): Boolean =
        bytes.size >= PNG_MAGIC.size && bytes.size <= MAX_ICON_BYTES &&
            PNG_MAGIC.indices.all { bytes[it] == PNG_MAGIC[it] }

    private fun quadrant(deg: Int): Int {
        if (deg !in 0..270 || deg % 90 != 0) throw ProtocolException("orientation must be 0, 90, 180 or 270")
        return deg
    }

    private fun checkPackage(p: String): String {
        if (!PackageNames.isValid(p)) throw ProtocolException("invalid package name")
        return p
    }

    // ---- apps.list ----

    /** Trailing extension tag of `apps.list`: per-app categories. */
    const val EXT_CATEGORIES = 1

    fun decodeListRequest(body: ByteArray): Boolean = DeviceCodec.decodeBoolBody(body)

    /** Labels and version names are clamped to the wire limits; entries with invalid package names are dropped. */
    fun encodeAppList(apps: List<AppEntry>): ByteArray {
        val valid = apps.filter { PackageNames.isValid(it.packageName) }
        if (valid.size > MAX_APPS) throw ProtocolException("too many apps")
        val w = WireWriter(2 + valid.size * 64).u16(valid.size)
        for (a in valid) {
            w.string(a.packageName, MAX_PACKAGE_LEN)
                .string(Utf8.truncate(a.label, MAX_LABEL_LEN), MAX_LABEL_LEN)
                .string(Utf8.truncate(a.versionName, MAX_VERSION_NAME_LEN), MAX_VERSION_NAME_LEN)
                .bool(a.isSystem)
                .i64(a.lastUpdateMs)
        }
        // Extension 1 (after every entry; older readers ignore trailing bytes): tag u8 = 1, u16 count
        // (equal to the entry count), then one u8 per entry in the same order: category + 1, where 0
        // is CATEGORY_UNDEFINED and 1..255 are ApplicationInfo.CATEGORY_* 0..254.
        w.u8(EXT_CATEGORIES).u16(valid.size)
        for (a in valid) w.u8(if (a.category in 0..254) a.category + 1 else 0)
        return w.bytes()
    }

    fun decodeAppList(body: ByteArray): List<AppEntry> {
        val r = WireReader(body)
        val n = r.u16()
        if (n > MAX_APPS) throw ProtocolException("too many apps")
        val out = List(n) {
            AppEntry(
                packageName = checkPackage(r.string(MAX_PACKAGE_LEN)),
                label = r.string(MAX_LABEL_LEN),
                versionName = r.string(MAX_VERSION_NAME_LEN),
                isSystem = r.bool(),
                lastUpdateMs = r.u64(),
            )
        }
        if (!r.hasRemaining()) return out
        if (r.u8() != EXT_CATEGORIES) return out // a newer, unknown extension
        if (r.u16() != n) throw ProtocolException("category count mismatch")
        return out.map { it.copy(category = r.u8() - 1) }
    }

    // ---- apps.icons ----

    fun encodeIconsRequest(packages: List<String>): ByteArray {
        if (packages.size > MAX_ICON_PACKAGES) throw ProtocolException("too many icon packages")
        val w = WireWriter().u16(packages.size)
        packages.forEach { w.string(checkPackage(it), MAX_PACKAGE_LEN) }
        return w.bytes()
    }

    fun decodeIconsRequest(body: ByteArray): List<String> {
        val r = WireReader(body)
        val n = r.u16()
        if (n > MAX_ICON_PACKAGES) throw ProtocolException("too many icon packages")
        val out = List(n) { checkPackage(r.string(MAX_PACKAGE_LEN)) }
        r.finish()
        return out
    }

    /** Skips icons that are not a valid PNG within the cap, and stops before the body budget. */
    fun encodeIcons(icons: List<AppIcon>): ByteArray {
        val keep = ArrayList<AppIcon>(minOf(icons.size, MAX_ICON_PACKAGES))
        var total = 0
        for (i in icons) {
            if (keep.size == MAX_ICON_PACKAGES) break
            if (!PackageNames.isValid(i.packageName) || !isPng(i.png)) continue
            if (total + i.png.size > MAX_ICONS_BODY_BYTES) break
            total += i.png.size
            keep += i
        }
        val w = WireWriter(2 + total + keep.size * 40).u16(keep.size)
        keep.forEach { w.string(it.packageName, MAX_PACKAGE_LEN).blob(it.png, MAX_ICON_BYTES) }
        return w.bytes()
    }

    fun decodeIcons(body: ByteArray): List<AppIcon> {
        val r = WireReader(body)
        val n = r.u16()
        if (n > MAX_ICON_PACKAGES) throw ProtocolException("too many icons")
        val out = List(n) {
            val pkg = checkPackage(r.string(MAX_PACKAGE_LEN))
            val buf = r.blob(MAX_ICON_BYTES)
            val png = ByteArray(buf.remaining()).also { buf.get(it) }
            if (!isPng(png)) throw ProtocolException("icon is not a PNG")
            AppIcon(pkg, png)
        }
        r.finish()
        return out
    }

    // ---- camera ----

    fun encodeSensors(s: CameraSensorInfo): ByteArray =
        WireWriter(6).u16(quadrant(s.backOrientation)).u16(quadrant(s.frontOrientation)).bool(s.hasBack).bool(s.hasFront).bytes()

    fun decodeSensors(body: ByteArray): CameraSensorInfo {
        val r = WireReader(body)
        val s = CameraSensorInfo(quadrant(r.u16()), quadrant(r.u16()), r.bool(), r.bool())
        r.finish()
        return s
    }

    fun encodeOrientation(e: OrientationEvent): ByteArray {
        if (e.displayRotation !in 0..3) throw ProtocolException("display rotation out of range")
        return WireWriter(3).u16(quadrant(e.physicalDeg)).u8(e.displayRotation).bytes()
    }

    fun decodeOrientation(body: ByteArray): OrientationEvent {
        val r = WireReader(body)
        val deg = quadrant(r.u16())
        val rot = r.u8()
        if (rot > 3) throw ProtocolException("display rotation out of range")
        r.finish()
        return OrientationEvent(deg, rot)
    }

    fun decodeWatchRequest(body: ByteArray): Boolean = DeviceCodec.decodeBoolBody(body)

    fun decodeTorchAction(body: ByteArray): TorchAction {
        val r = WireReader(body)
        val a = TorchAction.fromCode(r.u8())
        r.finish()
        return a
    }

    fun encodeTorch(s: TorchState): ByteArray {
        if (s.on && !s.available) throw ProtocolException("torch on without a flash unit")
        return WireWriter(2).bool(s.available).bool(s.on).bytes()
    }

    fun decodeTorch(body: ByteArray): TorchState {
        val r = WireReader(body)
        val s = TorchState(r.bool(), r.bool())
        r.finish()
        if (s.on && !s.available) throw ProtocolException("torch on without a flash unit")
        return s
    }
}
