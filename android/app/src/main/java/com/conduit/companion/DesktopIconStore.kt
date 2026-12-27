package com.conduit.companion

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * Takes what the computer asks of the desktop's icons (see [DesktopIconsRequest]) and answers with the
 * icons. The manifest guards it with DUMP, so only the adb shell can send it. A computer that draws icons
 * itself, or knows nothing of them, never asks, and then there are none here.
 */
class DesktopIconsReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != DesktopIconsRequest.ACTION) return
        val display = if (intent.hasExtra(DesktopIconsRequest.EXTRA_DISPLAY)) {
            intent.getIntExtra(DesktopIconsRequest.EXTRA_DISPLAY, 0)
        } else {
            null
        }
        val request = DesktopIconsRequest.parse(
            what = intent.getStringExtra(DesktopIconsRequest.EXTRA_DO),
            displayId = display,
            packages = intent.getStringExtra(DesktopIconsRequest.EXTRA_PACKAGES),
            windows = intent.getStringExtra(DesktopIconsRequest.EXTRA_WINDOWS),
        ) ?: return
        val icons = DesktopIconStore.of(context).handle(request)
        if (isOrderedBroadcast) setResultData(DesktopIconsRequest.answer(icons))
    }
}

/**
 * The desktop's icons. They stay on the phone, where the user moves them; which display shows them and
 * where the windows are is only known for a running PC Mode. Main thread.
 */
internal class DesktopIconStore private constructor(context: Context) {
    private val prefs = CompanionPrefs.prefs(context)
    private val listeners = LinkedHashSet<() -> Unit>()

    /** `null` until somebody chose some. */
    var icons: List<DesktopIcon>? = prefs.getString(KEY, null)?.let(DesktopIcons::decode)
        private set
    private var shownOn: Int? = null
    private var windows: Map<String, DesktopWindowBounds.Box> = emptyMap()

    fun handle(request: DesktopIconsRequest): List<DesktopIcon>? {
        when (request) {
            is DesktopIconsRequest.Show -> if (shownOn != request.displayId) {
                shownOn = request.displayId
                windows = emptyMap()
                changed()
            }
            DesktopIconsRequest.Hide -> if (shownOn != null) {
                shownOn = null
                changed()
            }
            is DesktopIconsRequest.Replace -> set(DesktopIcons.of(request.packages))
            is DesktopIconsRequest.Add -> set(DesktopIcons.add(icons.orEmpty(), request.packageName))
            is DesktopIconsRequest.Remove -> set(DesktopIcons.remove(icons.orEmpty(), request.packageName))
            is DesktopIconsRequest.Windows -> windows = request.bounds
        }
        return icons
    }

    /** Empty where the icons are not shown. */
    fun shown(displayId: Int): List<DesktopIcon> = if (shownOn == displayId) icons.orEmpty() else emptyList()

    /** Where the app's window is now; `null`: it has none. */
    fun window(packageName: String): DesktopWindowBounds.Box? = windows[packageName]

    fun set(next: List<DesktopIcon>) {
        if (next == icons) return
        icons = next
        prefs.edit().putString(KEY, DesktopIcons.encode(next)).apply()
        changed()
    }

    fun listen(l: () -> Unit) {
        listeners += l
    }

    fun unlisten(l: () -> Unit) {
        listeners -= l
    }

    private fun changed() = listeners.toList().forEach { it() }

    companion object {
        private const val KEY = "desktop_icons"
        private var store: DesktopIconStore? = null

        fun of(context: Context): DesktopIconStore =
            store ?: DesktopIconStore(context.applicationContext).also { store = it }
    }
}
