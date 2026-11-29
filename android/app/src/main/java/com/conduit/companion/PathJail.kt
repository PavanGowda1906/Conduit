package com.conduit.companion

import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.Path

/**
 * Maps virtual paths (`/`, `/DCIM/a.jpg`, also spelled `/sdcard/...` or `/storage/emulated/0/...`)
 * onto files under the canonical storage [root], and refuses anything that could leave it:
 * `..` segments, NUL bytes, and symlinks whose real target lies outside the root (all `403`).
 */
class PathJail(root: File) {
    val root: File = root.canonicalFile
    private val rootPath: Path = this.root.toPath()

    private fun segments(input: String): List<String> {
        if (input.indexOf('\u0000') >= 0) throw VfsException(Rpc.STATUS_FORBIDDEN, "NUL in path")
        if (!input.startsWith("/") || Utf8.length(input) > VfsCodec.MAX_PATH_LEN) {
            throw VfsException(Rpc.STATUS_BAD_REQUEST, "path must be absolute")
        }
        val out = ArrayList<String>()
        for (seg in input.split('/')) {
            when (seg) {
                "", "." -> Unit
                ".." -> throw VfsException(Rpc.STATUS_FORBIDDEN, "path traversal")
                else -> out += seg
            }
        }
        return out
    }

    private fun stripAlias(segs: List<String>): List<String> = when {
        segs.size >= 3 && segs[0] == "storage" && segs[1] == "emulated" && segs[2] == "0" -> segs.drop(3)
        segs.isNotEmpty() && segs[0] == "sdcard" -> segs.drop(1)
        else -> segs
    }

    /** Canonical virtual form (`/` or `/a/b`). */
    fun normalize(input: String): String = "/" + stripAlias(segments(input)).joinToString("/")

    /** `/`, `/sdcard`, `/storage`, `/storage/emulated/0` in any spelling (fails closed). */
    fun isProtected(input: String): Boolean {
        val segs = try {
            segments(input)
        } catch (_: VfsException) {
            return true
        }
        val lexical = "/" + segs.joinToString("/")
        return lexical in PROTECTED || stripAlias(segs).isEmpty()
    }

    /** Resolves [input] to a file inside the root, following symlinks only to check containment. */
    fun resolve(input: String): File {
        val virtual = normalize(input)
        val file = if (virtual == "/") root else File(root, virtual.substring(1))
        ensureInside(file)
        return file
    }

    /** As [resolve], but refuses the storage roots (for delete / rename). */
    fun resolveMutable(input: String): File {
        if (isProtected(input)) throw VfsException(Rpc.STATUS_FORBIDDEN, "protected root")
        val f = resolve(input)
        if (f == root) throw VfsException(Rpc.STATUS_FORBIDDEN, "protected root")
        return f
    }

    /** Virtual path of a file under the root, or null if it is outside. */
    fun virtualOf(file: File): String? {
        val abs = file.absolutePath
        val rp = root.path
        return when {
            abs == rp -> "/"
            abs.startsWith("$rp/") -> abs.substring(rp.length)
            else -> null
        }
    }

    private fun ensureInside(file: File) {
        val real = realOrNearest(file.toPath())
        if (real != rootPath && !real.startsWith(rootPath)) {
            throw VfsException(Rpc.STATUS_FORBIDDEN, "path escapes storage root")
        }
    }

    /** Real path of [p]; for paths that do not exist yet, the real path of the nearest existing ancestor plus the rest. */
    private fun realOrNearest(p: Path, hops: Int = 0): Path {
        if (hops > MAX_LINK_HOPS) throw VfsException(Rpc.STATUS_FORBIDDEN, "too many symlinks")
        var existing: Path = p.toAbsolutePath()
        val tail = ArrayDeque<String>()
        while (!Files.exists(existing, LinkOption.NOFOLLOW_LINKS)) {
            tail.addFirst(existing.fileName?.toString() ?: break)
            existing = existing.parent ?: break
        }
        val real: Path = try {
            existing.toRealPath()
        } catch (_: IOException) {
            // A dangling symlink: judge it by where it points.
            if (!Files.isSymbolicLink(existing)) throw VfsException(Rpc.STATUS_FORBIDDEN, "unresolvable path")
            val parent = existing.parent ?: throw VfsException(Rpc.STATUS_FORBIDDEN, "unresolvable path")
            val target = parent.resolve(Files.readSymbolicLink(existing)).normalize()
            return tail.fold(realOrNearest(target, hops + 1)) { acc, s -> acc.resolve(s) }
        }
        return tail.fold(real) { acc, s -> acc.resolve(s) }
    }

    companion object {
        val PROTECTED = setOf("/", "/sdcard", "/storage", "/storage/emulated/0")
        private const val MAX_LINK_HOPS = 16
    }
}
