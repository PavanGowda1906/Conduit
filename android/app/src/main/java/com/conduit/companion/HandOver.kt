package com.conduit.companion

import android.webkit.MimeTypeMap
import java.util.Base64
import java.util.Locale

/*
 * Files and pictures from the computer for the app that is open in the Mirror or PC Mode. The computer pastes a
 * picture, or has the open app show its own "send to" page (`GiveActivity`), and asks here over adb what became
 * of it (`CompanionStateProvider`). Only package names and one word are kept, in memory.
 */
object HandOver {
    const val OPENED = "opened"
    /** The app has no "send to" page for this. */
    const val NONE = "none"
    const val FAILED = "failed"

    private const val KEPT = 8
    private val lock = Object()
    private val readers = LinkedHashMap<String, Long>()
    private val outcomes = LinkedHashMap<String, String>()

    /** An app read the picture on the clipboard, [at] on the clock that counts from the phone's start. */
    fun read(by: String, at: Long) = synchronized(lock) {
        readers.remove(by)
        readers[by] = at
        trim(readers)
        lock.notifyAll()
    }

    /** Whether [by] read the picture after [since], waiting up to [timeout] ms for it. */
    fun awaitRead(by: String, since: Long, timeout: Long): Boolean = await(timeout) { (readers[by] ?: Long.MIN_VALUE) >= since }

    fun finished(id: String, outcome: String) = synchronized(lock) {
        outcomes[id] = outcome
        trim(outcomes)
        lock.notifyAll()
    }

    /** What became of the request [id]; null when it did not end within [timeout] ms. */
    fun awaitOutcome(id: String, timeout: Long): String? = synchronized(lock) {
        await(timeout) { id in outcomes }
        outcomes[id]
    }

    private fun await(timeout: Long, done: () -> Boolean): Boolean = synchronized(lock) {
        val end = System.nanoTime() + timeout * 1_000_000
        while (!done()) {
            val left = (end - System.nanoTime()) / 1_000_000
            if (left <= 0) return false
            lock.wait(left)
        }
        true
    }

    private fun trim(map: LinkedHashMap<*, *>) {
        while (map.size > KEPT) map.remove(map.keys.first())
    }
}

/** What the computer asked [GiveActivity] to hand to [to]: files it put below `Download/Conduit`, or the picture on the clipboard. */
data class GiveRequest(val id: String, val to: String, val paths: List<String>) {
    companion object {
        const val EXTRA_ID = "id"
        const val EXTRA_TO = "to"
        /** Phone paths as unpadded URL-safe Base64, so that no file name meets a shell. Without them: the clipboard's picture. */
        const val EXTRA_PATHS = "paths"
        private const val MAX_PATHS = 50

        fun parse(id: String?, to: String?, paths: Array<String>?): GiveRequest? {
            if (id == null || !id.matches(Regex("[A-Za-z0-9-]{1,40}"))) return null
            if (to == null || !DesktopLaunchRequest.isValidPackage(to)) return null
            if (paths == null) return GiveRequest(id, to, emptyList())
            if (paths.isEmpty() || paths.size > MAX_PATHS) return null
            val decoded = paths.map { encoded ->
                val path = try {
                    String(Base64.getUrlDecoder().decode(encoded), Charsets.UTF_8)
                } catch (_: IllegalArgumentException) {
                    return null
                }
                if (!ShareCodec.isOpenFilePath(path)) return null
                path
            }
            return GiveRequest(id, to, decoded)
        }

        /** The narrowest type that covers all of them, as share pages match on it. */
        fun commonMime(mimes: List<String>): String {
            mimes.distinct().singleOrNull()?.let { return it }
            val family = mimes.map { it.substringBefore('/') }.distinct().singleOrNull() ?: return "*/*"
            return "$family/*"
        }

        fun mimeOf(name: String): String =
            MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase(Locale.ROOT)) ?: "application/octet-stream"
    }
}
