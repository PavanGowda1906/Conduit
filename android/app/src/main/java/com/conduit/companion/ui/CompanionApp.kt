package com.conduit.companion.ui

import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.width
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsBottomHeight
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.zIndex
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.conduit.companion.CameraLens
import com.conduit.companion.PhoneSurface
import com.conduit.companion.R
import kotlinx.coroutines.delay

/**
 * Actions the screens can trigger; implemented by [com.conduit.companion.MainActivity].
 * Marked stable so screens skip recomposition when only the selected tab changes.
 */
@Stable
interface CompanionActions {
    fun toggleService()
    /** Disconnects; the paired computer may come back by itself after ten minutes, or on [resumeMac]. */
    fun disconnectMac()
    /** Keeps the paired computer out until [resumeMac]. */
    fun stayDisconnected()
    fun resumeMac()
    fun setWireless(enabled: Boolean)
    /** Phone-side kill switch for Wireless scrcpy: drops every bridge session at once and latches (F-18). */
    fun turnOffWirelessScrcpy()
    /** Clears the kill switch's latch; the computer then arms the bridge over USB as before. */
    fun allowWirelessScrcpy()
    fun scanQr()
    fun startCodePairing()
    fun cancelPairing()
    fun unpair()
    fun copyText(label: String, text: String, sensitive: Boolean)
    fun sendClipboard()
    /** Opens the system file picker and sends the picked files to the paired computer. */
    fun sendFiles()
    fun setCallAwareness(enabled: Boolean)
    /** Look up who is calling, on phones whose own alert doesn't reach Conduit. */
    fun setCallerLookup(enabled: Boolean)
    /** Let the computer find people by name when a call is started there. */
    fun setContactsForComputer(enabled: Boolean)
    fun openAccess(id: AccessId)
    fun openAppInfo()
    fun openBatterySettings()
    /** The page of the maker's own battery saver, or App info where the phone keeps it to itself. */
    fun openMakersSaver()
    /** The user has seen to it. */
    fun makersSaverDone()
    /** Stops the Find My Phone alarm. */
    fun stopRinging()
    /** Ends a wireless camera stream from this phone. */
    fun stopCamera()
    /** Asks the connected computer to open or close [surface]. */
    fun showOnComputer(surface: PhoneSurface, on: Boolean)
    /** Asks it to show the camera with this lens instead. */
    fun switchCamera(to: CameraLens)
}

/** A destructive or disruptive action waiting for the user to confirm it. */
data class ConfirmRequest(
    val icon: String,
    val title: String,
    val message: String,
    val action: DialogAction,
)

/** App-wide feedback: transient hints (snackbar) and confirmations (dialog). */
class CompanionFeedback {
    var hint by mutableStateOf<String?>(null)
        private set
    var hintId by mutableIntStateOf(0)
        private set
    var confirm by mutableStateOf<ConfirmRequest?>(null)

    fun showHint(message: String) {
        hint = message
        hintId++
    }

    fun dismissHint() {
        hint = null
    }

    fun ask(request: ConfirmRequest) {
        confirm = request
    }
}

val LocalFeedback = staticCompositionLocalOf { CompanionFeedback() }

/** What Android's bars and the camera's cut-out cover, on every side. */
val pageInsets: WindowInsets
    @Composable get() = WindowInsets.systemBars.union(WindowInsets.displayCutout)

/** Too low for a page of controls: most phones on their side. */
val lowScreen: Boolean
    @Composable get() = LocalConfiguration.current.screenHeightDp < 480

/** Lines of text stop being easy to read when they get longer, and switches move far from their words. */
val PageWidth = 600.dp

/** Two tiles side by side would cut their words: a narrow phone, or large text. */
internal fun oneColumn(widthDp: Int, fontScale: Float) = minOf(widthDp, PageWidth.value.toInt()) / fontScale < 340

/** Not even four short words fit beside each other. */
internal fun veryTight(widthDp: Int, fontScale: Float) = minOf(widthDp, PageWidth.value.toInt()) / fontScale < 250

val oneColumn: Boolean
    @Composable get() = oneColumn(LocalConfiguration.current.screenWidthDp, LocalDensity.current.fontScale)

val veryTight: Boolean
    @Composable get() = veryTight(LocalConfiguration.current.screenWidthDp, LocalDensity.current.fontScale)

/** Bottom inset that keeps content clear of the floating pill. */
val FloatingNavClearance = 96.dp

@Composable
fun CompanionApp(
    status: CompanionStatus,
    theme: ResolvedTheme,
    prefs: ThemePrefs,
    actions: CompanionActions,
    /** "Allow on the phone" was clicked on the computer: it is asked here, whatever Android allows already. */
    asksForContacts: Boolean = false,
    onAskedForContacts: () -> Unit = {},
) {
    val p = LocalPixelPalette.current
    val feedback = remember { CompanionFeedback() }
    var selected by rememberSaveable { mutableStateOf(Destination.Home) }
    // A full-screen route over the tabs ([CompanionRoutes]); null when only the tabs show.
    var route by rememberSaveable { mutableStateOf<String?>(null) }
    val openRoute: (String) -> Unit = remember { { r -> route = r } }
    val built = remember { mutableStateListOf(selected) }
    // One scroll position per destination, kept across tab switches.
    val scrolls = remember { Destination.entries.associateWith { ScrollState(0) } }
    val shift = with(LocalDensity.current) { 24.dp.roundToPx() }
    val boost = LocalMotionBoost.current

    val select: (Destination) -> Unit = remember(boost) {
        { target ->
            if (target != selected) {
                boost()
                if (target !in built) built.add(target)
                selected = target
            }
        }
    }

    // System back returns to Home before leaving the app.
    BackHandler(enabled = selected != Destination.Home && route == null) { select(Destination.Home) }
    BackHandler(enabled = route != null) { route = null }

    CompositionLocalProvider(LocalFeedback provides feedback) {
        // R-81: a plain Box; the window width comes from the configuration, so the whole app is
        // no longer subcomposed inside the layout pass for one boolean.
        val roomy = LocalConfiguration.current.screenWidthDp >= ROOMY_WIDTH_DP
        // What an open sheet covers is not there for a screen reader either.
        val covered = if (route != null) Modifier.clearAndSetSemantics { } else Modifier
        Box(Modifier.fillMaxSize().background(p.surface)) {
            // Every screen stays composed once built (prewarmed right after launch), so switching
            // tabs only animates alpha / translation in the draw phase: no first-frame composition.
            LaunchedEffect(Unit) {
                delay(350)
                Destination.entries.forEach { if (it !in built) built.add(it) }
            }
            Destination.entries.forEach { dest ->
                if (dest in built) {
                    key(dest) {
                        val active = dest == selected
                        // Task 15: a hidden tab keeps the status it last showed, so status changes
                        // recompose only the visible screen; it catches up when it is shown again.
                        val tabStatus = heldWhileHidden(active, status)
                        val shown = animateFloatAsState(if (active) 1f else 0f, PixelMotion.defaultSpatial(), label = "tab")
                        val dir = if (dest.ordinal >= selected.ordinal) 1f else -1f
                        Column(
                            Modifier
                                .fillMaxSize()
                                .zIndex(if (active) 1f else 0f)
                                .graphicsLayer {
                                    val v = shown.value
                                    alpha = v.coerceIn(0f, 1f)
                                    translationX = (1f - v) * shift * dir
                                    // Fade without a full-screen offscreen buffer per frame.
                                    compositingStrategy = CompositingStrategy.ModulateAlpha
                                }
                                .then(if (active) Modifier else Modifier.blockPointerInput())
                                .then(covered)
                                .verticalScroll(scrolls.getValue(dest))
                                .statusBarsPadding()
                                .windowInsetsPadding(pageInsets.only(WindowInsetsSides.Horizontal))
                                .wrapContentWidth(Alignment.CenterHorizontally)
                                .widthIn(max = PageWidth)
                                .padding(horizontal = 20.dp)
                                .padding(top = 12.dp),
                            verticalArrangement = Arrangement.spacedBy(20.dp),
                        ) {
                            when (dest) {
                                Destination.Home -> HomeScreen(tabStatus, actions, onOpen = select, onRoute = openRoute)
                                Destination.Connect -> ConnectScreen(tabStatus, actions)
                                Destination.Access -> AccessScreen(tabStatus, actions)
                                Destination.Settings -> SettingsScreen(tabStatus, theme, prefs, actions)
                            }
                            Spacer(Modifier.height(FloatingNavClearance))
                            Spacer(Modifier.windowInsetsBottomHeight(WindowInsets.navigationBars))
                        }
                    }
                }
            }

            StatusBarShade(Modifier.align(Alignment.TopCenter).zIndex(2f))

            Column(
                Modifier
                    .align(Alignment.BottomCenter)
                    .zIndex(2f) // above the active screen (zIndex 1)
                    .navigationBarsPadding()
                    .padding(bottom = 14.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                HintSnackbar(feedback)
                Row(covered, horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    FloatingNavPill(selected, status.attentionCount, onSelect = select)
                    // On a phone held upright Home's first card says the same, with the same button.
                    if (roomy) CompanionStatusPill(status, onClick = {
                        when (heroStage(status)) {
                            HeroStage.Unpaired -> actions.scanQr()
                            HeroStage.Off -> actions.toggleService()
                            HeroStage.Paused, HeroStage.PausedForAWhile -> actions.resumeMac()
                            HeroStage.Waiting, HeroStage.Connected -> select(Destination.Connect)
                        }
                    })
                }
            }

            RouteSheet(route, status, actions, onClose = { route = null })

            if (asksForContacts) {
                PixelDialog(
                    "contacts", stringResource(R.string.contacts_ask_title), stringResource(R.string.contacts_ask),
                    DialogAction(stringResource(R.string.contacts_allow), PillRole.Primary) { actions.setContactsForComputer(true) },
                    onDismiss = onAskedForContacts,
                )
            }
            feedback.confirm?.let { req ->
                PixelDialog(req.icon, req.title, req.message, req.action, onDismiss = { feedback.confirm = null })
            }
        }
    }
}

/**
 * [value] while [active]; otherwise the value from the last composition in which it was active.
 * A plain holder, not snapshot state: updating it never schedules a recomposition by itself.
 */
@Composable
private fun <T> heldWhileHidden(active: Boolean, value: T): T {
    val held = remember { TabHold(value) }
    return held.pick(active, value)
}

/** Pure part of [heldWhileHidden] (unit-tested). */
internal class TabHold<T>(private var last: T) {
    fun pick(active: Boolean, value: T): T {
        if (active) last = value
        return last
    }
}

/** Swallows touches for a screen that is composed but not on top. */
private fun Modifier.blockPointerInput(): Modifier = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) {
            awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() }
        }
    }
}

/** What scrolls up fades out before the clock and the icons of Android's status bar. */
@Composable
private fun StatusBarShade(modifier: Modifier) {
    val surface = LocalPixelPalette.current.surface
    Column(modifier.fillMaxWidth()) {
        Spacer(Modifier.fillMaxWidth().windowInsetsTopHeight(WindowInsets.statusBars).background(surface))
        Spacer(Modifier.fillMaxWidth().height(12.dp).background(Brush.verticalGradient(listOf(surface, surface.copy(alpha = 0f)))))
    }
}

/** Transient message above the nav pill, sliding up on the default spatial spring. */
@Composable
private fun HintSnackbar(feedback: CompanionFeedback) {
    val p = LocalPixelPalette.current
    val message = feedback.hint
    LaunchedEffect(feedback.hintId) {
        if (feedback.hint != null) {
            delay(2800)
            feedback.dismissHint()
        }
    }
    AnimatedVisibility(
        visible = message != null,
        enter = slideInVertically(PixelMotion.defaultSpatial()) { it / 2 } + fadeIn(PixelMotion.defaultEffects()) +
            scaleIn(PixelMotion.defaultSpatial(), initialScale = 0.94f),
        exit = slideOutVertically(PixelMotion.defaultSpatial()) { it / 2 } + fadeOut(PixelMotion.fastEffects()) +
            scaleOut(PixelMotion.fastEffects(), targetScale = 0.96f),
    ) {
        var last by remember { mutableStateOf("") }
        if (message != null) last = message
        Row(
            Modifier
                .padding(horizontal = 24.dp)
                .widthIn(max = 460.dp)
                // R-74: the only feedback for a disabled control, so it is announced.
                .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }
                .pixelElevated(20.dp)
                .padding(horizontal = 18.dp, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            PixelIcon("info", tint = p.primary, size = 20.dp)
            PixelText(last, PixelType.bodyMedium, p.onSurface)
        }
    }
}

/** Screen title + supporting line. */
@Composable
fun ScreenHeader(title: String, subtitle: String, trailing: (@Composable () -> Unit)? = null) {
    val p = LocalPixelPalette.current
    Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            PixelText(title, PixelType.headlineMedium, p.onSurface)
            Spacer(Modifier.height(4.dp))
            PixelText(subtitle, PixelType.bodyMedium, p.onSurfaceVariant)
        }
        if (trailing != null) {
            Box(Modifier.padding(start = 12.dp)) { trailing() }
        }
    }
}

/**
 * Full-screen sheet for a named [route], sliding up over the tabs on the default spatial spring
 * like a macOS sheet. Back (gesture or the close button) returns to the tabs.
 */
@Composable
private fun BoxScope.RouteSheet(route: String?, status: CompanionStatus, actions: CompanionActions, onClose: () -> Unit) {
    val p = LocalPixelPalette.current
    var last by remember { mutableStateOf(route) }
    if (route != null) last = route
    AnimatedVisibility(
        visible = route != null,
        modifier = Modifier.zIndex(3f).fillMaxSize(),
        enter = slideInVertically(PixelMotion.defaultSpatial()) { it / 3 } + fadeIn(PixelMotion.defaultEffects()),
        exit = slideOutVertically(PixelMotion.defaultSpatial()) { it / 3 } + fadeOut(PixelMotion.fastEffects()),
    ) {
        // The empty pointer input takes the touches on empty places; without it they reach the page below.
        Column(Modifier.fillMaxSize().background(p.surface).pointerInput(Unit) { }.windowInsetsPadding(pageInsets)) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = if (lowScreen) 0.dp else 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                PixelIconButton("close", "Close", onClick = onClose)
                Spacer(Modifier.width(12.dp))
                PixelText(routeTitle(last), PixelType.titleLarge.upTo(28.dp), p.onSurface)
            }
            Box(Modifier.weight(1f).fillMaxWidth()) {
                when (last) {
                    CompanionRoutes.REMOTE_PC -> com.conduit.companion.remotepc.RemotePcScreen(status, actions)
                    else -> Unit
                }
            }
        }
    }
}

internal fun routeTitle(route: String?): String = when (route) {
    CompanionRoutes.REMOTE_PC -> Names.CONTROL_COMPUTER
    else -> ""
}

/** Room for the nav pill plus a labelled status pill (R-81). */
private const val ROOMY_WIDTH_DP = 460
