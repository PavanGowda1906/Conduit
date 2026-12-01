package com.conduit.companion

import java.util.Locale

/*
 * Pure-JVM classification, baseline and dedup rules for screenshot handoff. No Android types live
 * here so every rule is exercised by the regular JVM unit tests.
 */

/** A MediaStore row that may be a finalized screenshot. */
data class ScreenshotCandidate(
    val mediaId: Long,
    /** `RELATIVE_PATH` as reported by MediaStore (`DCIM/Screenshots/`, trailing slash allowed). */
    val relativePath: String?,
    /** Canonical virtual path derived from `DATA`, when available. */
    val vfsPath: String?,
    /** Absolute path used only to decode the preview; never logged. */
    val absolutePath: String?,
    val name: String,
    val mime: String,
    val sizeBytes: Long,
    val width: Int,
    val height: Int,
    val takenMs: Long,
    val isPending: Boolean,
)

/** Captured when watching starts so screenshots that already existed are never pushed. */
data class ScreenshotBaseline(val maxMediaId: Long, val enabledAtMs: Long)

object ScreenshotClassifier {
    const val DIR_DCIM = "DCIM/Screenshots"
    const val DIR_PICTURES = "Pictures/Screenshots"
    const val DIR_CAMERA = "DCIM/Camera"
    const val DIR_PICTURES_CAMERA = "Pictures/Camera"

    /** Clock granularity between `DATE_ADDED`/`DATE_TAKEN` and the wall clock, in milliseconds. */
    const val CLOCK_SLACK_MS = 2_000L

    /** Normalizes a relative folder (slashes, leading `/`, case) or returns null when unsafe. */
    fun normalizeRelativePath(path: String?): String? {
        if (path == null) return null
        val cleaned = path.replace('\\', '/').trim('/')
        if (cleaned.isEmpty() || cleaned.indexOf('\u0000') >= 0) return null
        val segments = cleaned.split('/')
        if (segments.any { it.isEmpty() || it == "." || it == ".." }) return null
        return segments.joinToString("/")
    }

    /** True for a finalized screenshot or camera photo in a known capture folder (any case). */
    fun isHandoffImage(relativePath: String?, isPending: Boolean): Boolean {
        if (isPending) return false
        val normalized = normalizeRelativePath(relativePath)?.lowercase(Locale.ROOT) ?: return false
        return CAPTURE_DIRS.any { dir ->
            val lower = dir.lowercase(Locale.ROOT)
            normalized == lower || normalized.startsWith(lower + "/")
        }
    }

    private val CAPTURE_DIRS = listOf(DIR_DCIM, DIR_PICTURES, DIR_CAMERA, DIR_PICTURES_CAMERA)

    /** Builds `/dcim-or-pictures/.../name` after rejecting a name that could escape the folder. */
    fun canonicalVirtualPath(relativePath: String, name: String): String? {
        val dir = normalizeRelativePath(relativePath) ?: return null
        if (name.isEmpty() || name == "." || name == ".." || name.length > HandoffCodec.MAX_NAME_LEN) return null
        if (name.any { it == '/' || it == '\\' || it == '\u0000' }) return null
        return "/$dir/$name"
    }

    /** Both a newer MediaStore id and a timestamp captured after watching began are required. */
    fun isNewerThanBaseline(mediaId: Long, takenMs: Long, baseline: ScreenshotBaseline): Boolean =
        mediaId > baseline.maxMediaId && takenMs >= baseline.enabledAtMs - CLOCK_SLACK_MS
}

/**
 * Bounded least-recently-used set of `media_id`s. `LinkedHashMap` in access order evicts the
 * oldest entry once [capacity] is exceeded, so a long-lived service cannot grow without bound.
 */
class ScreenshotDeduplicator(private val capacity: Int = DEFAULT_CAPACITY) {
    private val seen = object : LinkedHashMap<Long, Unit>(capacity, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Long, Unit>?): Boolean =
            size > capacity
    }

    /** Returns true exactly once per id until it is evicted. */
    @Synchronized
    fun firstSighting(mediaId: Long): Boolean {
        if (seen.containsKey(mediaId)) return false
        seen[mediaId] = Unit
        return true
    }

    @Synchronized
    fun contains(mediaId: Long): Boolean = seen.containsKey(mediaId)

    @Synchronized
    fun clear() {
        seen.clear()
    }

    @Synchronized
    fun size(): Int = seen.size

    companion object {
        const val DEFAULT_CAPACITY = 64
    }
}
