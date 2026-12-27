package com.conduit.companion

import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.view.ContextMenu
import android.view.View
import android.widget.TextView
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException

/**
 * The Conduit PC Mode desktop (`scrcpy --new-display`), after Stitch's Home Screen: a procedural
 * monochrome wallpaper, a live clock and date top-left, and a "Conduit · <model>" pill top-right.
 * It gives phones whose OEM secondary-display launcher is blank (e.g. vivo) a real desktop.
 *
 * The Mac starts it as the display's home task (`--activityType 2`), so it stays behind the app
 * windows without a caption bar, and relaunches it for Home ("show desktop"). The Mac opens apps
 * through [DesktopLaunchActivity] as freeform windows with bounds, because delivering an intent to
 * this singleTask home task would bring it to the front and hide every freeform window.
 *
 * A computer whose PC Mode has its own bar asks for a plain desktop instead: only a picture, in the
 * colours it sends ([DesktopStyle]). One that asks for them also gets the user's app icons here
 * ([DesktopIconsRequest]), below the windows.
 *
 * Back never closes it. A finished desktop leaves the display without a home task, and the next
 * plain relaunch came back as a standard task, which OriginOS 6 draws with a full-width maximized
 * caption bar (`←  –  ❐  ✕`, tinted with the theme's primary color) over the clock and pill.
 */
class DesktopActivity : AppCompatActivity() {
    private var densityDpi = 0
    private val restyle = ::showStyle
    private val icons by lazy { DesktopIconStore.of(this) }
    private val iconsChanged = ::showIcons
    private val launcher = DesktopLauncher(this)

    /** Names and pictures of the icons' apps, and the packages they were looked up for. */
    private var faces: Map<String, DesktopIconLayer.Face> = emptyMap()
    private val lookedUp = HashSet<String>()
    private val loader = Executors.newSingleThreadExecutor()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // `input -d <id> keyevent 4` from the taskbar reaches the desktop whenever no app window
        // has focus; swallow it instead of finishing the home task. F-54: on the phone's own
        // display (an exported activity anyone can start there) Back finishes as usual.
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (DesktopBack.swallows(currentDisplayId())) return
                finish()
            }
        })
        bindContent()
        DesktopStyles.listen(restyle)
        icons.listen(iconsChanged)
    }

    override fun onDestroy() {
        DesktopStyles.unlisten(restyle)
        icons.unlisten(iconsChanged)
        loader.shutdownNow()
        super.onDestroy()
    }

    /** The display is known for sure only now; also after a move to another one. */
    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        showStyle()
    }

    /**
     * Size and density changes are handled in place (see `configChanges`), including a task that
     * moved between displays. The wallpaper rebuilds itself on a size change (onSizeChanged). Text
     * sizes are resolved to pixels at inflation, so a density change inflates the layout again.
     */
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (newConfig.densityDpi != densityDpi) bindContent() else showStyle()
    }

    private fun currentDisplayId(): Int = launcher.displayId()

    private fun bindContent() {
        densityDpi = resources.configuration.densityDpi
        setContentView(R.layout.activity_desktop)
        // Plus Jakarta Sans is a variable font (wght 200-800, default 400). Weights go on its wght
        // axis in code: textFontWeight alone fakes bold on older Android versions, and AppCompat's
        // text views reset an XML variation when they apply the font family.
        findViewById<TextView>(R.id.desktop_clock).setFontVariationSettings(WEIGHT_CLOCK)
        val pill = findViewById<TextView>(R.id.desktop_status_pill)
        pill.setFontVariationSettings(WEIGHT_PILL)
        pill.text = getString(R.string.desktop_status_pill, Build.MODEL)
        findViewById<DesktopIconLayer>(R.id.desktop_icons).run {
            onOpen = ::openApp
            onMoved = icons::set
            onMenu = ::iconMenu
        }
        showStyle()
    }

    private fun showStyle() {
        val style = DesktopStyles.of(currentDisplayId())
        findViewById<DesktopWallpaperView>(R.id.desktop_wallpaper).colors = style?.colors
        val label = if (style == null) View.VISIBLE else View.GONE
        findViewById<View>(R.id.desktop_now).visibility = label
        findViewById<View>(R.id.desktop_status).visibility = label
        showIcons()
    }

    private fun showIcons() {
        val shown = icons.shown(currentDisplayId())
        findViewById<DesktopIconLayer>(R.id.desktop_icons).run {
            topSpace = resources.getDimensionPixelSize(
                if (DesktopStyles.of(currentDisplayId()) == null) R.dimen.desktop_icons_below_clock else R.dimen.desktop_icons_top,
            )
            show(shown, faces)
        }
        val missing = shown.map { it.packageName }.filter(lookedUp::add)
        if (missing.isEmpty()) return
        try {
            loader.execute {
                val found = missing.mapNotNull { pkg -> face(pkg)?.let { pkg to it } }.toMap()
                runOnUiThread {
                    if (isDestroyed) return@runOnUiThread
                    faces = faces + found
                    showIcons()
                }
            }
        } catch (_: RejectedExecutionException) {
            // Closing.
        }
    }

    /** `null` for an app that is not installed any more. Off the main thread: pictures take a moment. */
    private fun face(packageName: String): DesktopIconLayer.Face? = runCatching {
        val app = DesktopLauncher.launcherActivity(packageManager, packageName)?.applicationInfo ?: return null
        DesktopIconLayer.Face(app.loadLabel(packageManager).toString(), app.loadIcon(packageManager))
    }.getOrNull()

    /** An app that has a window is shown where it is. */
    private fun openApp(packageName: String) {
        // Any failure only drops this launch; an uncaught exception would kill the companion process.
        runCatching { launcher.open(DesktopLaunchRequest(packageName, icons.window(packageName))) }
    }

    private fun iconMenu(menu: ContextMenu, packageName: String?) {
        fun item(title: Int, run: () -> Unit) {
            menu.add(title).setOnMenuItemClickListener {
                run()
                true
            }
        }
        val shown = icons.shown(currentDisplayId())
        if (packageName != null) {
            item(R.string.desktop_icon_open) { openApp(packageName) }
            item(R.string.desktop_icon_remove) { icons.set(DesktopIcons.remove(shown, packageName)) }
        } else if (shown.isNotEmpty()) {
            item(R.string.desktop_icons_arrange) {
                icons.set(DesktopIcons.arranged(shown) { faces[it]?.label ?: it })
            }
        }
    }

    private companion object {
        /** Stitch display-lg. */
        const val WEIGHT_CLOCK = "'wght' 600"

        /** Stitch label-sm. */
        const val WEIGHT_PILL = "'wght' 500"
    }
}

/** F-54: Back is swallowed only on PC Mode's virtual display, never on the phone's own (id 0). */
internal object DesktopBack {
    private const val DEFAULT_DISPLAY = 0 // android.view.Display.DEFAULT_DISPLAY

    fun swallows(displayId: Int): Boolean = displayId != DEFAULT_DISPLAY
}
