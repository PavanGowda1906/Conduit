package com.conduit.companion

import android.content.Context
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Shader
import android.util.AttributeSet
import android.view.View

/**
 * Stitch's dark monochrome desktop wallpaper, drawn procedurally: the `#0C0C0E` base, the
 * [DesktopWallpaper] wave bands with a soft highlight on their crests, then the 40% scrim. No
 * bitmaps and no animation. Paths and paints are rebuilt only when the size changes; [onDraw]
 * allocates nothing.
 */
class DesktopWallpaperView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0,
) : View(context, attrs, defStyleAttr) {
    private var paths: Array<Path> = emptyArray()
    private var paints: Array<Paint> = emptyArray()

    init {
        setWillNotDraw(false)
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        val bands = DesktopWallpaper.bands(w, h)
        paths = Array(bands.size) { pathOf(bands[it]) }
        paints = Array(bands.size) { paintOf(bands[it]) }
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        canvas.drawColor(DesktopWallpaper.BASE_COLOR)
        for (i in paths.indices) {
            canvas.drawPath(paths[i], paints[i])
        }
        canvas.drawColor(DesktopWallpaper.SCRIM_COLOR)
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
