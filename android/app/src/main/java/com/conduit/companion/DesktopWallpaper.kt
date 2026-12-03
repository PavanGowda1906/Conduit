package com.conduit.companion

import kotlin.math.PI
import kotlin.math.sin

/**
 * Geometry and tones of the PC Mode desktop wallpaper (Stitch Home Screen): layered monochrome
 * wave bands over the `#0C0C0E` base, then Stitch's `bg-surface/40` scrim. Pure and deterministic,
 * so [DesktopWallpaperView] builds its paths once per size and the shapes are unit tested.
 */
object DesktopWallpaper {
    /** Stitch `surface`. */
    const val BASE_COLOR = 0xFF0C0C0E.toInt()

    /** Stitch `surface` at 40% alpha, drawn over the bands. */
    const val SCRIM_COLOR = 0x660C0C0E

    /** Crests run this fraction of the width past each side of the view, so no band edge shows. */
    const val OVERSHOOT = 0.08f

    /** Cubic segments per crest. */
    const val SEGMENTS = 8

    data class Point(val x: Float, val y: Float)

    /** One cubic Bezier segment. It starts where the previous segment (or the crest) ends. */
    data class Cubic(val c1: Point, val c2: Point, val end: Point)

    /**
     * One wave band. The crest starts at [start] and runs left to right through [segments]; the
     * band is filled from the crest down to [bottom]. The fill is a vertical gradient from
     * [highlight] at [highlightTop] to [color] at [highlightBottom] and below.
     */
    data class Band(
        val start: Point,
        val segments: List<Cubic>,
        val bottom: Float,
        val highlightTop: Float,
        val highlightBottom: Float,
        val highlight: Int,
        val color: Int,
    ) {
        /** Where the crest ends, right of the view. */
        val end: Point get() = segments.lastOrNull()?.end ?: start

        /** Every crest knot and control point, left to right. */
        val points: List<Point> get() = listOf(start) + segments.flatMap { listOf(it.c1, it.c2, it.end) }
    }

    /** Crest centre line and swing (fractions of the height), waves across the crest, phase, tones. */
    private class Layer(
        val base: Float,
        val amplitude: Float,
        val cycles: Float,
        val phase: Float,
        val highlight: Int,
        val color: Int,
    )

    // Back to front. Each band sits lower and darker than the one behind it, and its lit crest
    // stands out against that band. All tones stay between #141417 and #2E2E34.
    private val layers = listOf(
        Layer(0.40f, 0.060f, 0.90f, 0.3f, 0xFF2E2E34.toInt(), 0xFF222226.toInt()),
        Layer(0.50f, 0.055f, 1.20f, 2.1f, 0xFF2A2A30.toInt(), 0xFF1E1E22.toInt()),
        Layer(0.60f, 0.050f, 0.80f, 4.0f, 0xFF26262B.toInt(), 0xFF1A1A1E.toInt()),
        Layer(0.70f, 0.050f, 1.40f, 1.2f, 0xFF212125.toInt(), 0xFF161619.toInt()),
        Layer(0.80f, 0.045f, 1.00f, 3.3f, 0xFF1C1C20.toInt(), 0xFF141417.toInt()),
    )

    /** Bands for a [width] x [height] view in pixels, back to front. Empty for an empty view. */
    fun bands(width: Int, height: Int): List<Band> {
        if (width <= 0 || height <= 0) return emptyList()
        val left = -width * OVERSHOOT
        val span = width * (1f + 2f * OVERSHOOT)
        val h = height.toFloat()
        return layers.map { band(it, left, span, h) }
    }

    private fun band(layer: Layer, left: Float, span: Float, h: Float): Band {
        // Knots 1..SEGMENTS+1 lie on the crest. The extra knot at each end only shapes the end
        // tangents. Catmull-Rom tangents turn the knots into a smooth chain of cubics whose control
        // points stay between their knots horizontally and within a third of the swing vertically.
        val knots = List(SEGMENTS + 3) { i ->
            val t = (i - 1).toFloat() / SEGMENTS
            Point(left + span * t, h * crestY(layer, t))
        }
        val segments = List(SEGMENTS) { s ->
            val p0 = knots[s]
            val p1 = knots[s + 1]
            val p2 = knots[s + 2]
            val p3 = knots[s + 3]
            Cubic(
                c1 = Point(p1.x + (p2.x - p0.x) / 6f, p1.y + (p2.y - p0.y) / 6f),
                c2 = Point(p2.x - (p3.x - p1.x) / 6f, p2.y - (p3.y - p1.y) / 6f),
                end = p2,
            )
        }
        val start = knots[1]
        val ys = listOf(start.y) + segments.flatMap { listOf(it.c1.y, it.c2.y, it.end.y) }
        return Band(
            start = start,
            segments = segments,
            bottom = h,
            highlightTop = ys.min(),
            highlightBottom = ys.max() + h * 0.06f,
            highlight = layer.highlight,
            color = layer.color,
        )
    }

    /** Crest height at [t] (0 = left end, 1 = right end) as a fraction of the view height. */
    private fun crestY(layer: Layer, t: Float): Float {
        val a = 2.0 * PI * layer.cycles * t + layer.phase
        val wave = (sin(a) + 0.35 * sin(2.3 * a + 1.7 * layer.phase)) / 1.35
        return layer.base + layer.amplitude * wave.toFloat()
    }
}
