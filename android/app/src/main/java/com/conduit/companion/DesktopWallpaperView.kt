package com.conduit.companion

import android.content.Context
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Shader
import android.util.AttributeSet
import android.view.View

/**
 * Stitch's dark monochrome desktop wallpaper, drawn procedurally: the `#0C0C0E` base, the
 * [DesktopWallpaper] wave bands with a soft highlight on their crests, then the 40% scrim. With
 * [colors] it is [DesktopPicture] instead. No bitmaps and no animation. Paths and paints are rebuilt only when the size changes; [onDraw]
 * allocates nothing.
 */
class DesktopWallpaperView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0,
) : View(context, attrs, defStyleAttr) {
    private var paths: Array<Path> = emptyArray()
    private var paints: Array<Paint> = emptyArray()

    /** The five colours of a plain desktop, or `null` for the first picture. */
    var colors: List<Int>? = null
        set(value) {
            if (field == value) return
            field = value
            build(width, height)
        }

    init {
        setWillNotDraw(false)
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        build(w, h)
    }

    private fun build(w: Int, h: Int) {
        val plain = colors
        if (plain != null) {
            buildPicture(w, h, plain)
            invalidate()
            return
        }
        val bands = DesktopWallpaper.bands(w, h)
        paths = Array(bands.size) { pathOf(bands[it]) }
        paints = Array(bands.size) { paintOf(bands[it]) }
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val first = colors == null
        if (first) canvas.drawColor(DesktopWallpaper.BASE_COLOR)
        for (i in paths.indices) {
            canvas.drawPath(paths[i], paints[i])
        }
        if (first) canvas.drawColor(DesktopWallpaper.SCRIM_COLOR)
    }

    /** The sky, then the three waves, in view pixels. */
    private fun buildPicture(w: Int, h: Int, colors: List<Int>) {
        val (sky, light, back, front, glow) = colors
        val at = DesktopPicture.place(w, h)
        val toView = Matrix().apply {
            setScale(at.scale, at.scale)
            postTranslate(at.x, at.y)
        }
        val shapes = mutableListOf(
            Path().apply { addRect(0f, 0f, DesktopPicture.WIDTH, DesktopPicture.HEIGHT, Path.Direction.CW) },
        )
        val fills = mutableListOf(
            fillOf(intArrayOf(sky, light), null, 1f, box(0f, 0f, DesktopPicture.WIDTH, DesktopPicture.HEIGHT, toView)),
        )
        DesktopPicture.crests.forEachIndexed { i, crest ->
            shapes += Path().apply {
                moveTo(DesktopPicture.left, crest.startY)
                for (c in crest.curves) cubicTo(c[0], c[1], c[2], c[3], c[4], c[5])
                lineTo(DesktopPicture.right, DesktopPicture.bottom)
                lineTo(DesktopPicture.left, DesktopPicture.bottom)
                close()
            }
            val box = box(DesktopPicture.left, crest.top, DesktopPicture.right, DesktopPicture.bottom, toView)
            fills += when (i) {
                0 -> fillOf(intArrayOf(back, light, glow), floatArrayOf(0f, 0.7f, 1f), 0.6f, box)
                1 -> fillOf(intArrayOf(front, back), null, 0.8f, box)
                else -> Paint(Paint.ANTI_ALIAS_FLAG).apply { color = front }
            }
        }
        shapes.forEach { it.transform(toView) }
        paths = shapes.toTypedArray()
        paints = fills.toTypedArray()
    }

    /** The unit square to this box, then to the view: gradients run over the box of what they fill. */
    private fun box(left: Float, top: Float, right: Float, bottom: Float, toView: Matrix) = Matrix().apply {
        setScale(right - left, bottom - top)
        postTranslate(left, top)
        postConcat(toView)
    }

    private fun fillOf(colors: IntArray, stops: FloatArray?, endY: Float, box: Matrix) =
        Paint(Paint.ANTI_ALIAS_FLAG or Paint.DITHER_FLAG).apply {
            shader = LinearGradient(0f, 0f, 1f, endY, colors, stops, Shader.TileMode.CLAMP).apply { setLocalMatrix(box) }
        }

    private fun pathOf(band: DesktopWallpaper.Band): Path = Path().apply {
        moveTo(band.start.x, band.start.y)
        for (s in band.segments) {
            cubicTo(s.c1.x, s.c1.y, s.c2.x, s.c2.y, s.end.x, s.end.y)
        }
        lineTo(band.end.x, band.bottom)
        lineTo(band.start.x, band.bottom)
        close()
    }

    private fun paintOf(band: DesktopWallpaper.Band): Paint =
        Paint(Paint.ANTI_ALIAS_FLAG or Paint.DITHER_FLAG).apply {
            style = Paint.Style.FILL
            shader = LinearGradient(
                0f,
                band.highlightTop,
                0f,
                band.highlightBottom,
                band.highlight,
                band.color,
                Shader.TileMode.CLAMP,
            )
        }
}
