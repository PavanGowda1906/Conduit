package com.conduit.companion.ui

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import com.conduit.companion.MacTheme
import com.conduit.companion.PhoneTheme
import kotlin.math.pow

/**
 * The same single-seed Material 3 Expressive roles the macOS app paints with (`PixelPalette.swift`),
 * so both companions render identical surfaces, accents and text colors.
 */
@Immutable
data class PixelPalette(
    val isDark: Boolean,
    val surface: Color,
    val surfaceContainerLowest: Color,
    val surfaceContainerLow: Color,
    val surfaceContainer: Color,
    val surfaceContainerHigh: Color,
    val surfaceContainerHighest: Color,
    val primary: Color,
    val onPrimary: Color,
    val primaryContainer: Color,
    val onPrimaryContainer: Color,
    val secondaryContainer: Color,
    val onSecondaryContainer: Color,
    val onSurface: Color,
    val onSurfaceVariant: Color,
    val outline: Color,
    val outlineVariant: Color,
    val error: Color,
    val errorContainer: Color,
    val onErrorContainer: Color,
    val seed: Color,
) {
    /** The main button: [primaryContainer] hardly stands out from a light card, so light themes use [primary], as the Mac does. */
    val strong = if (isDark) primaryContainer else ensureContrast(primary, onPrimary, 4.5)
    val onStrong = if (isDark) ensureContrast(onPrimaryContainer, primaryContainer, 4.5) else onPrimary

    /** Roles in `MacTheme.ROLES` order. */
    fun roles(): List<Color> = listOf(
        surface, surfaceContainerLowest, surfaceContainerLow, surfaceContainer, surfaceContainerHigh,
        surfaceContainerHighest, primary, onPrimary, primaryContainer, onPrimaryContainer,
        secondaryContainer, onSecondaryContainer, onSurface, onSurfaceVariant, outline, outlineVariant,
        error, errorContainer, onErrorContainer, seed,
    )

    companion object {
        private fun rgb(v: Int) = Color(0xFF000000.toInt() or v)

        /** macOS `PixelPalette.pixelBlueDark`, value for value. */
        val PixelBlueDark = PixelPalette(
            isDark = true,
            surface = rgb(0x111318),
            surfaceContainerLowest = rgb(0x0C0E13),
            surfaceContainerLow = rgb(0x191C20),
            surfaceContainer = rgb(0x1E2025),
            surfaceContainerHigh = rgb(0x23262C),
            surfaceContainerHighest = rgb(0x2D3037),
            primary = rgb(0xD3E2FF),
            onPrimary = rgb(0x0A315B),
            primaryContainer = rgb(0xA8C7FA),
            onPrimaryContainer = rgb(0x062E6F),
            secondaryContainer = rgb(0x464951),
            onSecondaryContainer = rgb(0xD8DAE3),
            onSurface = rgb(0xE2E2E9),
            onSurfaceVariant = rgb(0xC3C6D0),
            outline = rgb(0x8D9199),
            outlineVariant = rgb(0x43474F),
            error = rgb(0xFFB4AB),
            errorContainer = rgb(0x93000A),
            onErrorContainer = rgb(0xFFDAD6),
            seed = rgb(0xA8C7FA),
        )

        /** macOS `PixelPalette.pixelBlueLight` (single-seed derivation, hue 217°, saturation 0.33). */
        val PixelBlueLight: PixelPalette = derive(hue = 217.0 / 360.0, saturation = 0.33, isDark = false)

        /** Port of macOS `PixelPalette.derive`: a tonal scale from one hue and a muted saturation. */
        fun derive(hue: Double, saturation: Double, isDark: Boolean): PixelPalette {
            val h = ((hue % 1.0) + 1.0) % 1.0
            val s = saturation.coerceIn(0.0, 0.55)
            val n = (s * 0.28).coerceAtMost(0.14)
            fun c(sat: Double, bri: Double) = hsb(h, sat, bri)
            return if (isDark) {
                val pc = c(s, 0.96)
                PixelPalette(
                    isDark = true,
                    surface = c(n * 1.1, 0.095), surfaceContainerLowest = c(n * 1.2, 0.072),
                    surfaceContainerLow = c(n, 0.125), surfaceContainer = c(n * 0.95, 0.145),
                    surfaceContainerHigh = c(n * 0.9, 0.172), surfaceContainerHighest = c(n * 0.85, 0.215),
                    primary = c((s * 0.55).coerceAtLeast(0.02), 0.99), onPrimary = c((s * 1.8).coerceAtMost(0.88), 0.28),
                    primaryContainer = pc, onPrimaryContainer = c((s * 1.9).coerceAtMost(0.92), 0.32),
                    secondaryContainer = c(n * 0.8, 0.30), onSecondaryContainer = c(n * 0.4, 0.86),
                    onSurface = c(n * 0.35, 0.91), onSurfaceVariant = c(n * 0.45, 0.78),
                    outline = c(n * 0.4, 0.58), outlineVariant = c(n * 0.6, 0.31),
                    error = rgb(0xFFB4AB), errorContainer = rgb(0x93000A), onErrorContainer = rgb(0xFFDAD6),
                    seed = pc,
                )
            } else {
                val ls = (s * 0.85).coerceAtMost(0.48)
                val pc = c((ls * 0.52).coerceAtLeast(0.02), 0.96)
                PixelPalette(
                    isDark = false,
                    surface = c(n * 0.35, 0.975), surfaceContainerLowest = Color.White,
                    surfaceContainerLow = c(n * 0.42, 0.945), surfaceContainer = c(n * 0.48, 0.922),
                    surfaceContainerHigh = c(n * 0.54, 0.896), surfaceContainerHighest = c(n * 0.58, 0.865),
                    primary = c((ls * 1.65).coerceAtMost(0.78), 0.58), onPrimary = Color.White,
                    primaryContainer = pc, onPrimaryContainer = c((ls * 1.85).coerceAtMost(0.90), 0.24),
                    secondaryContainer = c(n * 0.65, 0.84), onSecondaryContainer = c(n * 0.7, 0.19),
                    onSurface = c(n * 0.6, 0.13), onSurfaceVariant = c(n * 0.55, 0.32),
                    outline = c(n * 0.4, 0.49), outlineVariant = c(n * 0.45, 0.78),
                    error = rgb(0xBA1A1A), errorContainer = rgb(0xFFDAD6), onErrorContainer = rgb(0x410002),
                    seed = pc,
                )
            }
        }

        /** The Mac's palette exactly as it is painted on the Mac. */
        fun fromMac(theme: MacTheme): PixelPalette {
            val c = MacTheme.ROLES.indices.map { rgb(theme.color(it)) }
            return PixelPalette(
                isDark = theme.isDark,
                surface = c[0], surfaceContainerLowest = c[1], surfaceContainerLow = c[2], surfaceContainer = c[3],
                surfaceContainerHigh = c[4], surfaceContainerHighest = c[5], primary = c[6], onPrimary = c[7],
                primaryContainer = c[8], onPrimaryContainer = c[9], secondaryContainer = c[10],
                onSecondaryContainer = c[11], onSurface = c[12], onSurfaceVariant = c[13], outline = c[14],
                outlineVariant = c[15], error = c[16], errorContainer = c[17], onErrorContainer = c[18], seed = c[19],
            )
        }

        /**
         * The phone's own Material You palette, mapped exactly like the Mac's "Phone" dynamic color
         * (`ThemeRoleMapper.roles(for: TonalPalettes)`), so both sides agree.
         */
        fun fromPhone(theme: PhoneTheme, isDark: Boolean): PixelPalette? {
            if (!theme.available) return null
            fun a1(t: Int) = rgb(theme.color(0, t))
            fun a2(t: Int) = rgb(theme.color(1, t))
            fun n1(t: Int) = rgb(theme.color(3, t))
            fun n2(t: Int) = rgb(theme.color(4, t))
            // Tone indices: 0→0, 1→10, 2→50, 3→100, 4→200 … 11→900, 12→1000
            return if (isDark) {
                PixelPalette(
                    isDark = true,
                    surface = mix(n1(11), n1(12), 0.35f),
                    surfaceContainerLowest = mix(n1(11), n1(12), 0.55f),
                    surfaceContainerLow = n1(11),
                    surfaceContainer = mix(n1(11), n1(10), 0.25f),
                    surfaceContainerHigh = mix(n1(11), n1(10), 0.5f),
                    surfaceContainerHighest = n1(10),
                    primary = a1(3), onPrimary = a1(10),
                    primaryContainer = a1(4), onPrimaryContainer = ensureContrast(a1(10), a1(4), 4.5),
                    secondaryContainer = a2(9), onSecondaryContainer = a2(3),
                    onSurface = n1(3), onSurfaceVariant = n2(4), outline = n2(6), outlineVariant = n2(9),
                    error = rgb(0xFFB4AB), errorContainer = rgb(0x93000A), onErrorContainer = rgb(0xFFDAD6),
                    seed = a1(7),
                )
            } else {
                PixelPalette(
                    isDark = false,
                    surface = mix(n1(1), n1(2), 0.5f),
                    surfaceContainerLowest = n1(0),
                    surfaceContainerLow = n1(2),
                    surfaceContainer = mix(n1(2), n1(3), 0.5f),
                    surfaceContainerHigh = n1(3),
                    surfaceContainerHighest = mix(n1(3), n1(4), 0.4f),
                    primary = a1(8), onPrimary = n1(0),
                    primaryContainer = a1(3), onPrimaryContainer = a1(11),
                    secondaryContainer = a2(3), onSecondaryContainer = a2(11),
                    onSurface = n1(11), onSurfaceVariant = n2(9), outline = n2(7), outlineVariant = n2(4),
                    error = rgb(0xBA1A1A), errorContainer = rgb(0xFFDAD6), onErrorContainer = rgb(0x410002),
                    seed = a1(7),
                )
            }
        }

        private fun hsb(h: Double, s: Double, b: Double): Color =
            Color.hsv((h * 360.0).toFloat(), s.toFloat().coerceIn(0f, 1f), b.toFloat().coerceIn(0f, 1f))

        fun mix(a: Color, b: Color, t: Float): Color = Color(
            red = a.red + (b.red - a.red) * t,
            green = a.green + (b.green - a.green) * t,
            blue = a.blue + (b.blue - a.blue) * t,
            alpha = 1f,
        )

        private fun luminance(c: Color): Double {
            fun lin(v: Float): Double = if (v <= 0.04045f) v / 12.92 else ((v + 0.055) / 1.055).pow(2.4)
            return 0.2126 * lin(c.red) + 0.7152 * lin(c.green) + 0.0722 * lin(c.blue)
        }

        fun contrast(a: Color, b: Color): Double {
            val la = luminance(a) + 0.05
            val lb = luminance(b) + 0.05
            return maxOf(la, lb) / minOf(la, lb)
        }

        /** Moves [fg] toward white or black until it reaches [ratio] on [bg]. */
        fun ensureContrast(fg: Color, bg: Color, ratio: Double): Color {
            if (contrast(fg, bg) >= ratio) return fg
            val target = if (luminance(bg) < 0.18) Color.White else Color.Black
            var lo = 0f
            var hi = 1f
            repeat(16) {
                val mid = (lo + hi) / 2f
                if (contrast(mix(fg, target, mid), bg) >= ratio) hi = mid else lo = mid
            }
            return mix(fg, target, hi)
        }
    }
}

val LocalPixelPalette = staticCompositionLocalOf { PixelPalette.PixelBlueDark }
