package com.conduit.companion.ui

import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorProducer
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.conduit.companion.R

/** Plus Jakarta Sans type scale, matching macOS `PixelTypography`. */
@OptIn(ExperimentalTextApi::class)
object PixelType {
    private fun jakarta(weight: Int) = Font(
        R.font.plus_jakarta_sans,
        weight = FontWeight(weight),
        variationSettings = FontVariation.Settings(FontVariation.weight(weight)),
    )

    val Jakarta = FontFamily(jakarta(400), jakarta(500), jakarta(600), jakarta(700))

    private fun style(size: Int, weight: Int, tracking: Float = 0f, numeric: Boolean = false) = TextStyle(
        fontFamily = Jakarta,
        fontWeight = FontWeight(weight),
        fontSize = size.sp,
        lineHeight = (size * 1.3f).sp,
        letterSpacing = tracking.sp,
        fontFeatureSettings = if (numeric) "tnum" else null,
        platformStyle = PlatformTextStyle(includeFontPadding = false),
    )

    val displaySmall = style(32, 600, -0.4f)
    val headlineMedium = style(24, 600, -0.2f)
    val titleLarge = style(20, 600)
    val titleMedium = style(16, 600)
    val labelLarge = style(14, 600)
    val bodyMedium = style(14, 400)
    val bodySmall = style(12, 400)
    val labelMedium = style(12, 500)
    val labelSmall = style(11, 500, 0.3f)

    fun numeric(size: Int, weight: Int = 500) = style(size, weight, numeric = true)
}

/** This style, but with large text no bigger than [limit]: for words with a fixed place, like digits in boxes. */
@Composable
internal fun TextStyle.upTo(limit: Dp): TextStyle = with(LocalDensity.current) {
    if (fontSize.toDp() <= limit) this@upTo else copy(fontSize = limit.toSp(), lineHeight = limit.toSp() * 1.2f)
}

/** Material Symbols Rounded with live FILL / wght / opsz axes (same font file as the Mac). */
@OptIn(ExperimentalTextApi::class)
object PixelSymbols {
    private val cache = HashMap<Triple<Boolean, Int, Int>, FontFamily>()

    fun family(filled: Boolean, weight: Int, opticalSize: Int): FontFamily = synchronized(cache) {
        cache.getOrPut(Triple(filled, weight, opticalSize)) {
            FontFamily(
                Font(
                    R.font.material_symbols_rounded,
                    weight = FontWeight(weight),
                    variationSettings = FontVariation.Settings(
                        FontVariation.Setting("FILL", if (filled) 1f else 0f),
                        FontVariation.weight(weight),
                        FontVariation.Setting("opsz", opticalSize.toFloat()),
                    ),
                ),
            )
        }
    }
}

@Composable
private fun SymbolGlyph(name: String, size: Dp, filled: Boolean, weight: Int, tint: ColorProducer, modifier: Modifier = Modifier) {
    val glyph = PixelIconCodepoints[name] ?: '\u25CF'
    val fontSize: TextUnit = with(LocalDensity.current) { size.toSp() }
    val opsz = size.value.toInt().coerceIn(20, 48)
    BasicText(
        text = glyph.toString(),
        // R-74: an icon-font code point is not text; callers label the control, not the glyph.
        modifier = modifier.clearAndSetSemantics { },
        color = tint,
        style = TextStyle(
            fontFamily = PixelSymbols.family(filled, weight, opsz),
            fontSize = fontSize,
            lineHeight = fontSize,
            textAlign = TextAlign.Center,
            platformStyle = PlatformTextStyle(includeFontPadding = false),
            lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.Both),
        ),
    )
}

/** One icon, outlined or filled. [tint] is read at draw time, so color animations skip recomposition. */
@Composable
fun PixelIcon(
    name: String,
    tint: Color,
    modifier: Modifier = Modifier,
    size: Dp = 20.dp,
    filled: Boolean = false,
    weight: Int = 500,
) {
    Box(modifier.size(size), contentAlignment = Alignment.Center) {
        SymbolGlyph(name, size, filled, weight, { tint })
    }
}

/** [PixelIcon] whose tint is read at draw time (for animated colors). */
@Composable
fun PixelIcon(
    name: String,
    tint: ColorProducer,
    modifier: Modifier = Modifier,
    size: Dp = 20.dp,
    filled: Boolean = false,
    weight: Int = 500,
) {
    Box(modifier.size(size), contentAlignment = Alignment.Center) {
        SymbolGlyph(name, size, filled, weight, tint)
    }
}

/** Cross-fades the outlined and filled glyphs on fast effects, like the Mac's `PixelMorphIcon`. */
@Composable
fun PixelMorphIcon(
    name: String,
    filled: Boolean,
    tint: Color,
    modifier: Modifier = Modifier,
    size: Dp = 20.dp,
    weight: Int = 500,
) = PixelMorphIcon(name, filled, { tint }, modifier, size, weight)

@Composable
fun PixelMorphIcon(
    name: String,
    filled: Boolean,
    tint: ColorProducer,
    modifier: Modifier = Modifier,
    size: Dp = 20.dp,
    weight: Int = 500,
) {
    val fill = animateFloatAsState(if (filled) 1f else 0f, PixelMotion.fastEffects(), label = "fill")
    Box(modifier.size(size), contentAlignment = Alignment.Center) {
        SymbolGlyph(name, size, false, weight, tint, Modifier.graphicsLayer { alpha = 1f - fill.value })
        SymbolGlyph(
            name, size, true, weight, tint,
            Modifier.graphicsLayer {
                alpha = fill.value
                val s = 0.86f + 0.14f * fill.value
                scaleX = s
                scaleY = s
            },
        )
    }
}
