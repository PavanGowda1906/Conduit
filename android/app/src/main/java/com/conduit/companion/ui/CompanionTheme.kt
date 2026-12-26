package com.conduit.companion.ui

import android.content.Context
import android.content.res.Configuration
import android.os.Build
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import com.conduit.companion.MacTheme
import com.conduit.companion.PhoneThemeBridge
import androidx.compose.animation.animateColorAsState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State

/** Where the companion UI takes its colors from. */
enum class ThemeSource(val label: String) {
    /** The palette the Mac is painting with right now (sent over `theme.set`). */
    MatchMac("Match computer"),
    /** This phone's Material You palette (Android 12+). */
    MaterialYou("Material You"),
    PixelBlue("Pixel Blue"),
}

enum class AppearanceMode(val label: String) { System("System"), Light("Light"), Dark("Dark") }

/**
 * The Mac's last palette, persisted so the companion keeps matching it while disconnected.
 * Written from the RPC worker thread, read as Compose state on the main thread.
 */
object MacThemeStore {
    private const val PREFS = "conduit_theme"
    private const val KEY_NAME = "mac_theme_name"
    private const val KEY_DARK = "mac_theme_dark"
    private const val KEY_COLORS = "mac_theme_colors"

    private var appContext: Context? = null
    private val state = mutableStateOf<MacTheme?>(null)

    val current: MacTheme? get() = state.value

    fun init(context: Context) {
        val app = context.applicationContext
        appContext = app
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val name = prefs.getString(KEY_NAME, null) ?: return
        val colors = prefs.getString(KEY_COLORS, null)?.split(',')?.mapNotNull { it.toIntOrNull() }
        if (colors == null || colors.size != MacTheme.ROLES.size) return
        state.value = runCatching { MacTheme(name, prefs.getBoolean(KEY_DARK, true), colors.toIntArray()) }.getOrNull()
    }

    /** Thread-safe: called from the session's RPC worker. */
    fun update(theme: MacTheme) {
        android.os.Handler(android.os.Looper.getMainLooper()).post {
            if (state.value == theme) return@post
            state.value = theme
            appContext?.getSharedPreferences(PREFS, Context.MODE_PRIVATE)?.edit()
                ?.putString(KEY_NAME, theme.name)
                ?.putBoolean(KEY_DARK, theme.isDark)
                ?.putString(KEY_COLORS, theme.rgbValues().joinToString(","))
                ?.apply()
        }
    }
}

/** User choices for the companion theme, as Compose state backed by SharedPreferences. */
@Stable
class ThemePrefs private constructor(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences("conduit_theme", Context.MODE_PRIVATE)

    var source by mutableStateOf(
        prefs.getString("source", null)?.let { runCatching { ThemeSource.valueOf(it) }.getOrNull() } ?: ThemeSource.MatchMac,
    )
        private set

    var appearance by mutableStateOf(
        prefs.getString("appearance", null)?.let { runCatching { AppearanceMode.valueOf(it) }.getOrNull() } ?: AppearanceMode.System,
    )
        private set

    fun updateSource(value: ThemeSource) {
        source = value
        prefs.edit().putString("source", value.name).apply()
    }

    fun updateAppearance(value: AppearanceMode) {
        appearance = value
        prefs.edit().putString("appearance", value.name).apply()
    }

    companion object {
        @Volatile private var instance: ThemePrefs? = null

        fun get(context: Context): ThemePrefs =
            instance ?: synchronized(this) { instance ?: ThemePrefs(context).also { instance = it } }
    }
}

/** What the theme resolved to, with a human-readable reason for the Settings screen. */
data class ResolvedTheme(val palette: PixelPalette, val description: String)

fun resolveTheme(context: Context, prefs: ThemePrefs, systemDark: Boolean): ResolvedTheme {
    val dark = when (prefs.appearance) {
        AppearanceMode.System -> systemDark
        AppearanceMode.Light -> false
        AppearanceMode.Dark -> true
    }
    fun pixelBlue() = if (dark) PixelPalette.PixelBlueDark else PixelPalette.PixelBlueLight
    fun materialYou(): PixelPalette? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            PixelPalette.fromPhone(PhoneThemeBridge.read(context), dark)
        } else {
            null
        }

    return when (prefs.source) {
        ThemeSource.MatchMac -> {
            val mac = MacThemeStore.current
            if (mac != null) {
                ResolvedTheme(PixelPalette.fromMac(mac), "Using ${mac.name} from your computer.")
            } else {
                val fallback = materialYou()
                ResolvedTheme(
                    fallback ?: pixelBlue(),
                    "Connect to your computer once to pick up its theme. Using ${if (fallback != null) "Material You" else "Pixel Blue"} until then.",
                )
            }
        }
        ThemeSource.MaterialYou -> materialYou()?.let { ResolvedTheme(it, "Using this phone's Material You colors.") }
            ?: ResolvedTheme(pixelBlue(), "Material You needs Android 12 or newer. Using Pixel Blue.")
        ThemeSource.PixelBlue -> ResolvedTheme(pixelBlue(), "Using the Pixel Blue default.")
    }
}

/** Every role eases to its new value on the default-effects spring (theme switches cross-fade). */
@Composable
private fun animatedPalette(target: PixelPalette): PixelPalette {
    @Composable
    fun a(c: Color): State<Color> = animateColorAsState(c, PixelMotion.defaultEffects(), label = "palette")
    val r = target.roles().map { a(it) }
    return PixelPalette(
        isDark = target.isDark,
        surface = r[0].value, surfaceContainerLowest = r[1].value, surfaceContainerLow = r[2].value,
        surfaceContainer = r[3].value, surfaceContainerHigh = r[4].value, surfaceContainerHighest = r[5].value,
        primary = r[6].value, onPrimary = r[7].value, primaryContainer = r[8].value, onPrimaryContainer = r[9].value,
        secondaryContainer = r[10].value, onSecondaryContainer = r[11].value, onSurface = r[12].value,
        onSurfaceVariant = r[13].value, outline = r[14].value, outlineVariant = r[15].value, error = r[16].value,
        errorContainer = r[17].value, onErrorContainer = r[18].value, seed = r[19].value,
    )
}

/** Provides the resolved, animated palette to everything below it. */
@Composable
fun CompanionTheme(content: @Composable (ResolvedTheme) -> Unit) {
    val context = LocalContext.current
    val prefs = remember { ThemePrefs.get(context) }
    val systemDark = (LocalConfiguration.current.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
    // Read the inputs here (subscribing to them); resolve only when one of them changes.
    val source = prefs.source
    val appearance = prefs.appearance
    val mac = MacThemeStore.current
    val configuration = LocalConfiguration.current
    val resolved = remember(source, appearance, mac, systemDark, configuration) { resolveTheme(context, prefs, systemDark) }
    val palette = animatedPalette(resolved.palette)
    CompositionLocalProvider(LocalPixelPalette provides palette) {
        content(resolved)
    }
}
