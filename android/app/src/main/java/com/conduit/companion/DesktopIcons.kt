package com.conduit.companion

/** A place on the PC Mode desktop, counted from its top left. */
data class DesktopCell(val column: Int, val row: Int)

/** An app icon on the PC Mode desktop. [cell]: where the user put it; `null` is the next free place. */
data class DesktopIcon(val packageName: String, val cell: DesktopCell? = null)

/**
 * The icons on the PC Mode desktop: where each one goes, and how they are kept. Pure Kotlin, so it is
 * unit tested. The Linux app draws its own icons above the picture with the same rules
 * (`linux/conduit-gtk/src/pcmode/model.rs`).
 */
object DesktopIcons {
    /** Most icons kept. */
    const val MAX = 60
    private const val MAX_CELL = 999

    /** Valid packages only, each once, at most [MAX]. */
    fun of(packages: List<String>): List<DesktopIcon> =
        packages.filter(PackageNames::isValid).distinct().take(MAX).map { DesktopIcon(it) }

    /** At the next free place. */
    fun add(icons: List<DesktopIcon>, packageName: String): List<DesktopIcon> =
        if (icons.size >= MAX || !PackageNames.isValid(packageName) || icons.any { it.packageName == packageName }) {
            icons
        } else {
            icons + DesktopIcon(packageName)
        }

    fun remove(icons: List<DesktopIcon>, packageName: String): List<DesktopIcon> =
        icons.filter { it.packageName != packageName }

    /**
     * Where each icon goes on a desktop of [columns] x [rows]: its own cell, or else the next free one
     * from the top left, column by column. `null`: no room.
     */
    fun cells(icons: List<DesktopIcon>, columns: Int, rows: Int): List<DesktopCell?> {
        val taken = HashSet<DesktopCell>()
        val own = icons.map { i -> i.cell?.takeIf { it.column in 0 until columns && it.row in 0 until rows && taken.add(it) } }
        val free = (0 until columns).asSequence()
            .flatMap { c -> (0 until rows).asSequence().map { r -> DesktopCell(c, r) } }
            .filter { it !in taken }
            .iterator()
        return own.map { it ?: if (free.hasNext()) free.next() else null }
    }

    /**
     * The icons after number [index] was dropped on [to]. Everything stays where it is [shown]; an icon
     * that was there takes the old place of the dropped one.
     */
    fun drop(icons: List<DesktopIcon>, shown: List<DesktopCell?>, index: Int, to: DesktopCell): List<DesktopIcon> {
        val from = shown.getOrNull(index)
        return icons.mapIndexed { i, icon ->
            val now = shown.getOrNull(i)
            val cell = when {
                i == index -> to
                // One without room keeps what the user chose for a larger desktop.
                now == null -> icon.cell
                now == to -> from
                else -> now
            }
            icon.copy(cell = cell)
        }
    }

    /** Sorted by name, without gaps. */
    fun arranged(icons: List<DesktopIcon>, label: (String) -> String): List<DesktopIcon> =
        icons.map { DesktopIcon(it.packageName) }.sortedBy { label(it.packageName).lowercase() }

    /** `com.a.b@2.0,com.c.d` */
    fun encode(icons: List<DesktopIcon>): String = icons.joinToString(",") { i ->
        i.packageName + (i.cell?.let { "@${it.column}.${it.row}" } ?: "")
    }

    /** What can't be read is left out. */
    fun decode(text: String): List<DesktopIcon> = text.split(',').mapNotNull { part ->
        val name = part.substringBefore('@')
        if (!PackageNames.isValid(name)) return@mapNotNull null
        val at = part.substringAfter('@', "").split('.').map { it.toIntOrNull()?.takeIf { n -> n in 0..MAX_CELL } }
        val (column, row) = if (at.size == 2) at[0] to at[1] else null to null
        DesktopIcon(name, if (column != null && row != null) DesktopCell(column, row) else null)
    }.distinctBy { it.packageName }.take(MAX)
}

/**
 * What the computer asks of the icons:
 * `cmd activity broadcast -a [ACTION] -p com.conduit.companion --ei display <N> --es do <what>`
 * with `--es packages <a,b>` or `--es windows <package:left:top:right:bottom,…>`. The phone keeps the icons
 * and answers every request with them ([answer]).
 */
sealed interface DesktopIconsRequest {
    /** Draw the icons on this display from now on. */
    data class Show(val displayId: Int) : DesktopIconsRequest
    data object Hide : DesktopIconsRequest

    /** These instead of what is there. */
    data class Replace(val packages: List<String>) : DesktopIconsRequest
    data class Add(val packageName: String) : DesktopIconsRequest
    data class Remove(val packageName: String) : DesktopIconsRequest

    /** Where the open apps' windows are, so that an icon shows a window where it was. */
    data class Windows(val bounds: Map<String, DesktopWindowBounds.Box>) : DesktopIconsRequest

    companion object {
        const val ACTION = "com.conduit.companion.action.DESKTOP_ICONS"
        const val EXTRA_DISPLAY = "display"
        const val EXTRA_DO = "do"
        const val EXTRA_PACKAGES = "packages"
        const val EXTRA_WINDOWS = "windows"
        const val MAX_WINDOWS = 64
        private const val ANSWER = "icons:"

        /** `null` for anything that is not exactly one of these, and for the phone's own display. */
        fun parse(what: String?, displayId: Int?, packages: String?, windows: String?): DesktopIconsRequest? {
            fun one(): String? = packages?.takeIf(PackageNames::isValid)
            return when (what) {
                "show" -> displayId?.takeIf { it > 0 }?.let(::Show)
                "hide" -> Hide
                "replace" -> packages?.let { Replace(DesktopIcons.of(it.split(',')).map(DesktopIcon::packageName)) }
                "add" -> one()?.let(::Add)
                "remove" -> one()?.let(::Remove)
                "windows" -> windows?.let { Windows(parseWindows(it)) }
                else -> null
            }
        }

        /** The packages on the desktop, or `icons:?` as long as nobody chose any. */
        fun answer(icons: List<DesktopIcon>?): String =
            ANSWER + (icons?.joinToString(",") { it.packageName } ?: "?")

        private fun parseWindows(text: String): Map<String, DesktopWindowBounds.Box> {
            val out = LinkedHashMap<String, DesktopWindowBounds.Box>()
            for (part in text.split(',').take(MAX_WINDOWS)) {
                val fields = part.split(':')
                if (fields.size != 5 || !PackageNames.isValid(fields[0])) continue
                val edges = fields.drop(1).mapNotNull { f ->
                    f.toIntOrNull()?.takeIf { it in -DesktopLaunchRequest.COORDINATE_LIMIT..DesktopLaunchRequest.COORDINATE_LIMIT }
                }
                if (edges.size != 4 || edges[2] <= edges[0] || edges[3] <= edges[1]) continue
                // The first of an app is its top window.
                out.getOrPut(fields[0]) { DesktopWindowBounds.Box(edges[0], edges[1], edges[2], edges[3]) }
            }
            return out
        }
    }
}

/** How many cells fit on a desktop, and where they are. All sizes in the same unit. */
class DesktopGrid(width: Int, height: Int, private val left: Int, private val top: Int, private val cell: Int) {
    val columns: Int = ((width - left) / cell).coerceAtLeast(0)
    val rows: Int = ((height - top) / cell).coerceAtLeast(0)

    fun x(c: DesktopCell): Int = left + c.column * cell
    fun y(c: DesktopCell): Int = top + c.row * cell

    /** `null` beside the cells. */
    fun at(x: Float, y: Float): DesktopCell? {
        val column = Math.floorDiv((x - left).toInt(), cell)
        val row = Math.floorDiv((y - top).toInt(), cell)
        return if (x < left || y < top || column >= columns || row >= rows) null else DesktopCell(column, row)
    }
}
