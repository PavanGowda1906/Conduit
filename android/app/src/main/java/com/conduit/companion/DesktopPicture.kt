package com.conduit.companion

import kotlin.math.max

/**
 * How the PC Mode desktop looks when the computer asks for a plain one: only a picture in five colours,
 * without clock and pill, because the computer has its own bar around it. The computer sends
 * `cmd activity broadcast -a [ACTION] -p com.conduit.companion --ei display <N> --es colors
 * <rrggbb,rrggbb,rrggbb,rrggbb,rrggbb>` before the desktop starts and whenever the user chooses other
 * colours ([DesktopStyleReceiver]). Computers that do not ask get the first picture
 * ([DesktopWallpaper]) with its clock.
 *
 * Pure Kotlin, so the checks and the geometry are unit tested. The computer draws the same picture
 * (`linux/conduit-gtk/src/pcmode/phone_desktop.rs`); change both together.
 */
data class DesktopStyle(
    val displayId: Int,
    /** Opaque: sky at the top left and bottom right, back wave, front wave, light on the back wave. */
    val colors: List<Int>,
) {
    companion object {
        const val ACTION = "com.conduit.companion.action.DESKTOP_STYLE"
        const val EXTRA_DISPLAY = "display"
        const val EXTRA_COLORS = "colors"
        const val COLORS = 5
        private const val HEX = 6

        /** `null` for the phone's own display and for anything but exactly five colours. */
        fun parse(displayId: Int?, colors: String?): DesktopStyle? {
            if (displayId == null || displayId <= 0 || colors == null) return null
            if (colors.length != COLORS * HEX + COLORS - 1) return null
            val parts = colors.split(',')
            if (parts.size != COLORS) return null
            val parsed = parts.map { p ->
                if (p.length != HEX || p.any { it !in '0'..'9' && it !in 'a'..'f' }) return null
                0xFF000000.toInt() or p.toInt(16)
            }
            return DesktopStyle(displayId, parsed)
        }
    }
}

/**
 * Geometry of the plain desktop: three waves on a [WIDTH] x [HEIGHT] area that covers the desktop,
 * centred, and keeps its shape.
 */
object DesktopPicture {
    const val WIDTH = 1200f
    const val HEIGHT = 800f

    /** The waves run past the area by this much. */
    private const val PAST = 20f

    /** A crest from the left edge: two cubic curves, each as `x1, y1, x2, y2, x, y`. */
    class Crest(val startY: Float, val curves: List<FloatArray>) {
        /** The highest place the gradient starts from: where the crest ends. */
        val top: Float get() = curves.last()[5]
    }

    val left = -PAST
    val right = WIDTH + PAST
    val bottom = HEIGHT + PAST

    /** Back to front. */
    val crests = listOf(
        Crest(560f, listOf(floatArrayOf(240f, 260f, 520f, 700f, 820f, 380f), floatArrayOf(1120f, 60f, 1120f, 120f, 1220f, 130f))),
        Crest(640f, listOf(floatArrayOf(260f, 380f, 520f, 800f, 840f, 500f), floatArrayOf(1160f, 200f, 1120f, 260f, 1220f, 270f))),
        Crest(730f, listOf(floatArrayOf(260f, 540f, 560f, 860f, 860f, 640f), floatArrayOf(1160f, 420f, 1130f, 440f, 1220f, 440f))),
    )

    class Place(val scale: Float, val x: Float, val y: Float)

    /** Where the area goes on a [width] x [height] view. */
    fun place(width: Int, height: Int): Place {
        val s = max(width / WIDTH, height / HEIGHT)
        return Place(s, (width - WIDTH * s) / 2f, (height - HEIGHT * s) / 2f)
    }
}
