package com.conduit.companion.remotepc

import android.graphics.BitmapFactory
import android.os.Handler
import android.os.Looper
import android.view.HapticFeedbackConstants
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import com.conduit.companion.CompanionPrefs
import com.conduit.companion.NotConnected
import com.conduit.companion.remotepc.RemotePcWire.Button
import com.conduit.companion.remotepc.RemotePcWire.Caps
import com.conduit.companion.remotepc.RemotePcWire.Event
import com.conduit.companion.remotepc.RemotePcWire.Media
import com.conduit.companion.remotepc.RemotePcWire.Mods
import com.conduit.companion.remotepc.RemotePcWire.Press
import com.conduit.companion.ui.CircleBadge
import com.conduit.companion.ui.CompanionActions
import com.conduit.companion.ui.CompanionStatus
import com.conduit.companion.ui.HeroStage
import com.conduit.companion.ui.LinkState
import com.conduit.companion.ui.LocalPixelPalette
import com.conduit.companion.ui.PageWidth
import com.conduit.companion.ui.PillRole
import com.conduit.companion.ui.PixelCard
import com.conduit.companion.ui.PixelIcon
import com.conduit.companion.ui.PixelPillButton
import com.conduit.companion.ui.PixelSegmentedButtons
import com.conduit.companion.ui.PixelText
import com.conduit.companion.ui.PixelType
import com.conduit.companion.ui.heroStage
import com.conduit.companion.ui.lowScreen
import com.conduit.companion.ui.pixelClickable
import com.conduit.companion.ui.upTo
import com.conduit.companion.ui.veryTight
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlin.math.hypot

private enum class Pane(val label: String) { Touchpad("Touchpad"), Keyboard("Keys"), Media("Media"), Screen("Screen") }

/**
 * "Control the computer": the phone as touchpad, keyboard, media / presentation remote and screen viewer
 * for the paired computer. Everything goes over the existing encrypted control tunnel; the
 * computer applies it only after its own user allowed this phone in its Settings, and it shows
 * that it is being controlled.
 *
 * Keep the name and the no-argument signature: `CompanionApp`'s route sheet calls it and draws
 * the title bar and close button.
 */
@Composable
fun RemotePcScreen(phone: CompanionStatus, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    var ui by remember { mutableStateOf(RemotePcLink.ui) }
    DisposableEffect(Unit) {
        val main = Handler(Looper.getMainLooper())
        val l: () -> Unit = { main.post { ui = RemotePcLink.ui } }
        RemotePcLink.subscribe(l)
        RemotePcLink.openScreen()
        ui = RemotePcLink.ui
        onDispose {
            RemotePcLink.closeScreen()
            RemotePcLink.unsubscribe(l)
        }
    }
    // A computer that never answers has an older Conduit.
    var timedOut by remember { mutableStateOf(false) }
    LaunchedEffect(ui.openEpoch, ui.connected) {
        timedOut = false
        if (ui.connected) {
            delay(4000)
            timedOut = RemotePcLink.ui.status == null
        }
    }
    var pane by remember { mutableStateOf(Pane.Touchpad) }
    LaunchedEffect(pane) {
        if (pane != Pane.Screen && RemotePcLink.ui.viewing) RemotePcLink.stopView()
    }
    val status = ui.status
    val ready = ui.connected && status?.enabled == true

    val page = if (lowScreen) Modifier else Modifier.widthIn(max = PageWidth)
    Column(
        // The controls share out the height they have; the words before them may need more than that.
        Modifier.fillMaxSize().then(if (ready) Modifier else Modifier.verticalScroll(rememberScrollState()))
            .padding(horizontal = 16.dp, vertical = if (lowScreen) 4.dp else 8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(if (lowScreen) 8.dp else 12.dp),
    ) {
        // A phone on its side, or with very large text, has no room for it, and the controls below say as much.
        if (!ready || !(lowScreen || veryTight)) StatusCard(ui, phone, timedOut, page)
        PixelSegmentedButtons(
            options = Pane.entries.map { it to it.label },
            selected = pane,
            onSelect = { pane = it },
            modifier = page,
            enabled = ready,
        )
        Box(Modifier.then(if (ready) Modifier.weight(1f) else Modifier).then(if (pane == Pane.Screen) Modifier else page).fillMaxWidth()) {
            if (!ready) {
                Column(
                    Modifier.fillMaxWidth().padding(vertical = if (lowScreen) 0.dp else 48.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    if (!lowScreen) CircleBadge("desktop_windows", highlighted = false, size = 72.dp)
                    PixelText(controlsAppear(ui.connected), PixelType.bodyMedium.copy(textAlign = TextAlign.Center), p.onSurfaceVariant)
                    if (ui.connected) {
                        PixelPillButton("Check again", icon = "refresh", height = 48.dp, onClick = { RemotePcLink.retry() })
                    } else when (heroStage(phone)) {
                        HeroStage.Paused, HeroStage.PausedForAWhile ->
                            PixelPillButton("Reconnect", icon = "play_arrow", role = PillRole.Primary, height = 48.dp, onClick = actions::resumeMac)
                        HeroStage.Off ->
                            PixelPillButton("Turn on Conduit", icon = "power_settings_new", role = PillRole.Primary, height = 48.dp, onClick = actions::toggleService)
                        HeroStage.Unpaired, HeroStage.Waiting, HeroStage.Connected -> Unit
                    }
                }
            } else {
                val caps = status?.caps ?: 0
                when (pane) {
                    Pane.Touchpad -> TouchpadPane(caps)
                    Pane.Keyboard -> KeyboardPane(caps)
                    Pane.Media -> MediaPane(caps)
                    Pane.Screen -> ScreenPane(caps, ui)
                }
            }
        }
    }
}

/** What the empty page is waiting for. */
internal fun controlsAppear(connected: Boolean) =
    if (connected) "The controls appear once the computer allows this phone." else "The controls appear once the computer is connected."

@Composable
private fun StatusCard(ui: RemotePcLink.Ui, phone: CompanionStatus, timedOut: Boolean, modifier: Modifier) {
    val p = LocalPixelPalette.current
    val s = ui.status
    val (title, body, on) = when {
        !ui.connected -> Triple(
            "Not connected",
            NotConnected.text(phone.pairState, phone.link == LinkState.ServiceStopped, phone.link == LinkState.Paused, phone.computerName),
            false,
        )
        s == null && timedOut -> Triple(
            "The computer did not answer",
            "Update Conduit on the computer, then allow this phone to control it in Conduit's Settings there.",
            false,
        )
        s == null -> Triple("Asking the computer…", "", false)
        !s.enabled -> Triple("Not allowed on the computer", s.detail, false)
        else -> Triple(
            "Ready",
            s.detail.ifBlank { "The computer shows that it is being controlled and can stop it at any time." },
            true,
        )
    }
    PixelCard(modifier, padding = PaddingValues(16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            CircleBadge(if (on) "desktop_windows" else "link_off", highlighted = on)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                PixelText(title, PixelType.titleMedium, p.onSurface)
                if (body.isNotBlank()) PixelText(body, PixelType.bodySmall, p.onSurfaceVariant)
            }
        }
    }
}

// MARK: - Touchpad

@Composable
private fun TouchpadPane(caps: Int) {
    val context = LocalContext.current
    var natural by remember { mutableStateOf(CompanionPrefs.touchpadNatural(context)) }
    var speed by remember { mutableFloatStateOf(CompanionPrefs.touchpadSpeed(context)) }
    fun keep(nat: Boolean, sp: Float) {
        natural = nat
        speed = sp
        CompanionPrefs.setTouchpad(context, nat, sp)
    }
    val scrolling = if (natural) "Natural scrolling" else "Classic scrolling"
    val speedText = "Speed ${"%.1f".format(speed)}×"
    val hasPointer = caps and Caps.POINTER != 0
    if (lowScreen) {
        // Beside each other: below the buttons only a strip would be left of the touchpad.
        Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Pad(hasPointer, natural, speed, Modifier.weight(1f).fillMaxHeight())
            Column(Modifier.weight(0.7f).widthIn(max = 320.dp).fillMaxHeight(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                MouseButtons(Modifier.weight(1f))
                Key(scrolling, Modifier.fillMaxWidth()) { keep(!natural, speed) }
                Key(speedText, Modifier.fillMaxWidth()) { keep(natural, nextSpeed(speed)) }
            }
        }
    } else {
        Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Pad(hasPointer, natural, speed, Modifier.weight(1f).fillMaxWidth())
            MouseButtons(Modifier.height(64.dp))
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Key(scrolling, Modifier.weight(1f)) { keep(!natural, speed) }
                Key(speedText, Modifier.weight(1f)) { keep(natural, nextSpeed(speed)) }
            }
        }
    }
}

/** 0.5, 1, 1.5, 2 and from the start again. */
internal fun nextSpeed(speed: Float) = if (speed >= 2f) 0.5f else speed + 0.5f

/** As on a mouse: "Left" stays left in every language. */
@Composable
private fun MouseButtons(modifier: Modifier) = LeftToRight {
    Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        HoldButton("Left", Button.Left, Modifier.weight(1f))
        HoldButton("Middle", Button.Middle, Modifier.weight(0.8f))
        HoldButton("Right", Button.Right, Modifier.weight(1f))
    }
}

/** Keys and mouse buttons keep the places they have on a real keyboard and mouse, also in right-to-left languages. */
@Composable
private fun LeftToRight(content: @Composable () -> Unit) =
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr, content = content)

@Composable
private fun Pad(hasPointer: Boolean, natural: Boolean, sensitivity: Float, modifier: Modifier) {
    val p = LocalPixelPalette.current
    val view = LocalView.current
    val density = LocalDensity.current.density
    var dragging by remember { mutableStateOf(false) }
    Box(
        modifier
            .clip(RoundedCornerShape(28.dp))
            .background(if (dragging) p.primaryContainer else p.surfaceContainerHigh)
            .semantics { contentDescription = "Touchpad" }
            .pointerInput(natural, sensitivity) {
                val slop = viewConfiguration.touchSlop
                awaitEachGesture {
                    val first = awaitFirstDown(requireUnconsumed = false)
                    val downAt = first.uptimeMillis
                    var lastAt = downAt
                    var upAt = downAt
                    var fingers = 1
                    var travel = 0f
                    var moved = false
                    var drag = false
                    while (true) {
                        val ev = if (!moved && !drag && fingers == 1) {
                            withTimeoutOrNull(Touchpad.HOLD_TO_DRAG_MS) { awaitPointerEvent() }
                        } else {
                            awaitPointerEvent()
                        }
                        if (ev == null) {
                            // Held still: press the left button; the next moves drag.
                            drag = true
                            dragging = true
                            view.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                            RemotePcLink.input.send(Event.Click(Button.Left, Press.Down))
                            continue
                        }
                        val pressed = ev.changes.filter { it.pressed }
                        if (pressed.isEmpty()) {
                            upAt = ev.changes.maxOfOrNull { it.uptimeMillis } ?: lastAt
                            break
                        }
                        fingers = maxOf(fingers, pressed.size)
                        var dx = 0f
                        var dy = 0f
                        for (c in pressed) {
                            val d = c.positionChange()
                            dx += d.x
                            dy += d.y
                        }
                        dx /= pressed.size
                        dy /= pressed.size
                        travel += hypot(dx, dy)
                        if (!moved && travel > slop) moved = true
                        val now = pressed.maxOf { it.uptimeMillis }
                        val dt = (now - lastAt).coerceAtLeast(1L)
                        lastAt = now
                        if (moved) {
                            val dxDp = dx / density
                            val dyDp = dy / density
                            if (pressed.size >= 2) {
                                RemotePcLink.input.scroll(
                                    Touchpad.scrollUnits(dxDp, natural),
                                    Touchpad.scrollUnits(dyDp, natural),
                                )
                            } else if (fingers == 1) {
                                val g = Touchpad.gain(hypot(dxDp, dyDp) / dt, sensitivity)
                                RemotePcLink.input.move(dxDp * g, dyDp * g)
                            }
                        }
                        ev.changes.forEach { it.consume() }
                    }
                    if (drag) {
                        RemotePcLink.input.send(Event.Click(Button.Left, Press.Up))
                        dragging = false
                    } else if (!moved && upAt - downAt <= Touchpad.TAP_MS + 100) {
                        Touchpad.tapButton(fingers)?.let {
                            view.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
                            RemotePcLink.input.send(Event.Click(it, Press.Tap))
                        }
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Column(Modifier.padding(12.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (!veryTight) PixelIcon("touch_app", tint = p.onSurfaceVariant, size = 36.dp)
            PixelText(
                when {
                    !hasPointer -> "This computer cannot move its pointer from here."
                    dragging -> "Dragging. Lift your finger to drop"
                    else -> "Slide to move, tap to click\nTwo fingers: slide to scroll, tap to right-click\nHold still, then slide to drag"
                },
                PixelType.bodySmall.upTo(18.dp).copy(textAlign = TextAlign.Center),
                p.onSurfaceVariant,
            )
        }
    }
}

/** A mouse button that stays down while held (for drags); a short press is a click. */
@Composable
private fun HoldButton(label: String, button: Button, modifier: Modifier) {
    val p = LocalPixelPalette.current
    val view = LocalView.current
    var down by remember { mutableStateOf(false) }
    Box(
        modifier
            .fillMaxSize()
            .drawBehind {
                drawRoundRect(if (down) p.primaryContainer else p.surfaceContainerHighest, cornerRadius = CornerRadius(20.dp.toPx()))
            }
            // A screen reader can't hold it down: its double tap is a click.
            .semantics {
                contentDescription = "$label mouse button"
                role = Role.Button
                onClick {
                    RemotePcLink.input.send(Event.Click(button, Press.Tap))
                    true
                }
            }
            .pointerInput(button) {
                awaitEachGesture {
                    awaitFirstDown()
                    down = true
                    view.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
                    RemotePcLink.input.send(Event.Click(button, Press.Down))
                    waitForUpOrCancellation()
                    RemotePcLink.input.send(Event.Click(button, Press.Up))
                    down = false
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        KeyText(label, if (down) p.onPrimaryContainer else p.onSurface)
    }
}

// MARK: - Keyboard

@Composable
private fun KeyboardPane(caps: Int) {
    val p = LocalPixelPalette.current
    val keyboard = RemotePcKeyboard.of(caps)
    var mods by remember { mutableIntStateOf(0) }
    var field by remember { mutableStateOf(TextFieldValue("")) }
    val sendKey: (Int) -> Unit = { code ->
        RemotePcLink.input.send(Event.Key(code, Press.Tap, mods))
        mods = 0
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (caps and Caps.KEYBOARD == 0) {
            PixelText("This computer cannot type from here.", PixelType.bodyMedium, p.onSurfaceVariant)
        }
        PixelText(
            if (caps and Caps.UNICODE_TEXT != 0) "Type here; the text appears on the computer as you type."
            else "Type here; the computer types US keyboard characters only.",
            PixelType.bodySmall,
            p.onSurfaceVariant,
        )
        BasicTextField(
            value = field,
            onValueChange = { next ->
                val old = field.text
                val new = next.text
                var common = 0
                while (common < old.length && common < new.length && old[common] == new[common]) common++
                repeat(old.length - common) { RemotePcLink.input.send(Event.Key(Keys.BACKSPACE)) }
                val added = new.substring(common)
                if (added.isNotEmpty()) {
                    val code = if (mods != 0 && added.length == 1) UsKeys.codeFor(added[0]) else null
                    if (code != null) sendKey(code) else RemotePcLink.input.send(Event.Text(added))
                }
                // Keep the local echo short; what was typed already lives on the computer.
                field = if (new.length > 64) TextFieldValue("") else next.copy(selection = TextRange(new.length))
            },
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 56.dp)
                .clip(RoundedCornerShape(20.dp))
                .background(p.surfaceContainerHigh)
                .padding(horizontal = 16.dp, vertical = 16.dp)
                .semantics { contentDescription = "Type on the computer" },
            textStyle = PixelType.bodyMedium.copy(color = p.onSurface),
            cursorBrush = SolidColor(p.primary),
            singleLine = true,
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Text, imeAction = ImeAction.Send),
            keyboardActions = KeyboardActions(onSend = {
                RemotePcLink.input.send(Event.Key(Keys.ENTER))
                field = TextFieldValue("")
            }),
        )
        Section("Tap, then press a key") {
            KeyRow {
                keyboard.modifiers.forEach { (label, bit) ->
                    val on = mods and bit != 0
                    Key(label, Modifier.weight(1f).semantics { selected = on }, on = on) { mods = mods xor bit }
                }
            }
        }
        Section("Keys") {
            KeyRow {
                Key("Esc", Modifier.weight(1f)) { sendKey(Keys.ESC) }
                Key("Tab", Modifier.weight(1f)) { sendKey(Keys.TAB) }
                Key("⌫", Modifier.weight(1f), "Backspace") { sendKey(Keys.BACKSPACE) }
                Key("Del", Modifier.weight(1f), "Delete") { sendKey(Keys.DELETE) }
                Key(keyboard.enter, Modifier.weight(1f)) { sendKey(Keys.ENTER) }
            }
            KeyRow {
                Key("Home", Modifier.weight(1f)) { sendKey(Keys.HOME) }
                Key("End", Modifier.weight(1f)) { sendKey(Keys.END) }
                Key("PgUp", Modifier.weight(1f), "Page up") { sendKey(Keys.PAGEUP) }
                Key("PgDn", Modifier.weight(1f), "Page down") { sendKey(Keys.PAGEDOWN) }
                Key("Space", Modifier.weight(1f)) { sendKey(Keys.SPACE) }
            }
            KeyRow {
                Spacer(Modifier.weight(1f))
                Key("↑", Modifier.weight(1f), "Up") { sendKey(Keys.UP) }
                Spacer(Modifier.weight(1f))
            }
            KeyRow {
                Key("←", Modifier.weight(1f), "Left") { sendKey(Keys.LEFT) }
                Key("↓", Modifier.weight(1f), "Down") { sendKey(Keys.DOWN) }
                Key("→", Modifier.weight(1f), "Right") { sendKey(Keys.RIGHT) }
            }
        }
        Section("Function keys") {
            LeftToRight {
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (n in 1..12) Key("F$n", Modifier.width(56.dp)) { sendKey(Keys.function(n)) }
                    Key(keyboard.printScreen, Modifier.width(if (keyboard.isMac) 104.dp else 72.dp), "Print Screen") { sendKey(Keys.PRINT) }
                }
            }
        }
        Section("Shortcuts") {
            keyboard.shortcuts.chunked(3).forEach { row ->
                KeyRow {
                    row.forEach { (label, key) -> Key(label, Modifier.weight(1f)) { RemotePcLink.input.send(key) } }
                }
            }
            KeyRow {
                Key(keyboard.launcher.first, Modifier.weight(1f), keyboard.launcher.second) { sendKey(Keys.LEFTMETA) }
                Key("Terminal", Modifier.weight(1f), "Control Alt T") {
                    RemotePcLink.input.send(Event.Key(Keys.T, Press.Tap, Mods.CTRL or Mods.ALT))
                }
            }
        }
    }
}

// MARK: - Media, presentation, power

@Composable
private fun MediaPane(caps: Int) {
    val p = LocalPixelPalette.current
    val keyboard = RemotePcKeyboard.of(caps)
    val media: (Media) -> Unit = { RemotePcLink.input.send(Event.MediaKey(it)) }
    val key: (Int) -> Unit = { RemotePcLink.input.send(Event.Key(it)) }
    var confirmLock by remember { mutableStateOf(false) }
    LaunchedEffect(confirmLock) {
        if (confirmLock) {
            delay(3000)
            confirmLock = false
        }
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Section("Media") {
            KeyRow {
                Key("Previous", Modifier.weight(1f), "Previous track") { media(Media.Previous) }
                PlayPauseKey(Modifier.weight(1.2f)) { media(Media.PlayPause) }
                Key("Next", Modifier.weight(1f), "Next track") { media(Media.Next) }
            }
            KeyRow {
                Key("Vol −", Modifier.weight(1f), "Volume down") { media(Media.VolumeDown) }
                Key("Mute", Modifier.weight(1f)) { media(Media.Mute) }
                Key("Vol +", Modifier.weight(1f), "Volume up") { media(Media.VolumeUp) }
                if (Media.Stop in keyboard.media) Key("Stop", Modifier.weight(1f), "Stop playback") { media(Media.Stop) }
            }
        }
        Section("Presentation") {
            KeyRow {
                Key("Start", Modifier.weight(1f), "Start presentation") { RemotePcLink.input.send(keyboard.startPresentation) }
                Key("Black", Modifier.weight(1f), "Black screen") { key(Keys.B) }
                Key("End", Modifier.weight(1f), "End presentation") { key(Keys.ESC) }
            }
            KeyRow {
                SlideKey("Previous slide", "←", Modifier.weight(1f)) { key(Keys.PAGEUP) }
                SlideKey("Next slide", "→", Modifier.weight(1f)) { key(Keys.PAGEDOWN) }
            }
        }
        Section("Power") {
            if (caps and Caps.LOCK != 0) {
                PixelPillButton(
                    if (confirmLock) "Tap again to lock" else "Lock the computer",
                    icon = "lock",
                    role = if (confirmLock) PillRole.Destructive else PillRole.Tonal,
                    fillWidth = true,
                    onClick = {
                        if (confirmLock) {
                            RemotePcLink.input.send(Event.Lock)
                            confirmLock = false
                        } else {
                            confirmLock = true
                        }
                    },
                )
            } else {
                PixelText(
                    if (keyboard.isMac) "Locking needs the Accessibility permission on the Mac."
                    else "Locking needs a screen locker on the computer (for example hyprlock or swaylock).",
                    PixelType.bodySmall,
                    p.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun SlideKey(label: String, glyph: String, modifier: Modifier, onClick: () -> Unit) {
    val p = LocalPixelPalette.current
    Box(
        modifier
            .heightIn(min = 120.dp)
            .pixelClickable(haptic = true, onClick = onClick)
            .drawBehind { drawRoundRect(p.secondaryContainer, cornerRadius = CornerRadius(28.dp.toPx())) }
            .semantics { contentDescription = label }
            .padding(8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            PixelText(glyph, PixelType.displaySmall, p.onSecondaryContainer)
            PixelText(label, PixelType.labelMedium.copy(textAlign = TextAlign.Center), p.onSecondaryContainer)
        }
    }
}

// MARK: - Screen view

@Composable
private fun ScreenPane(caps: Int, ui: RemotePcLink.Ui) {
    val p = LocalPixelPalette.current
    val view = LocalView.current
    if (caps and Caps.SCREEN_VIEW == 0) {
        PixelText(
            ui.status?.detail?.ifBlank { null } ?: "This computer cannot share its screen.",
            PixelType.bodyMedium,
            p.onSurfaceVariant,
        )
        return
    }
    val absolute = caps and Caps.ABSOLUTE_POINTER != 0
    var bitmap by remember { mutableStateOf<ImageBitmap?>(null) }
    val frame = ui.frame
    LaunchedEffect(frame?.seq) {
        val f = frame ?: return@LaunchedEffect
        val decoded = withContext(Dispatchers.Default) {
            runCatching { BitmapFactory.decodeByteArray(f.jpeg, 0, f.jpeg.size)?.asImageBitmap() }.getOrNull()
        }
        if (decoded != null) bitmap = decoded
    }
    DisposableEffect(Unit) {
        onDispose { if (RemotePcLink.ui.viewing) RemotePcLink.stopView() }
    }
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (ui.viewing) {
            PixelPillButton("Stop viewing", icon = "close", fillWidth = true, onClick = {
                RemotePcLink.stopView()
                bitmap = null
            })
        } else {
            PixelPillButton("Show the computer's screen", icon = "screen_share", role = PillRole.Primary, fillWidth = true, onClick = {
                val m = view.resources.displayMetrics
                RemotePcLink.startView(maxEdge = maxOf(m.widthPixels, m.heightPixels).coerceIn(640, 1600), fps = RemotePcKeyboard.of(caps).viewFps, quality = 60)
            })
        }
        PixelText(
            when {
                !ui.viewing -> "The screen is sent only while this view is open."
                absolute -> "Tap to click there · long-press to right-click."
                else -> "Viewing only: this computer's input method cannot click at a position."
            },
            PixelType.bodySmall,
            p.onSurfaceVariant,
        )
        Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            val bmp = bitmap
            if (ui.viewing && bmp != null && frame != null) {
                val ratio = frame.width.toFloat() / frame.height.toFloat()
                Image(
                    bitmap = bmp,
                    contentDescription = "The computer's screen",
                    contentScale = ContentScale.FillBounds,
                    modifier = Modifier
                        .fillMaxWidth()
                        .aspectRatio(ratio, matchHeightConstraintsFirst = ratio < 1f)
                        .clip(RoundedCornerShape(12.dp))
                        .pointerInput(absolute) {
                            if (!absolute) return@pointerInput
                            detectTapGestures(
                                onTap = { o ->
                                    val (x, y) = Touchpad.toScreen(o.x, o.y, size.width.toFloat(), size.height.toFloat())
                                    RemotePcLink.input.send(Event.MoveTo(x, y))
                                    RemotePcLink.input.send(Event.Click(Button.Left, Press.Tap))
                                },
                                onLongPress = { o ->
                                    view.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                                    val (x, y) = Touchpad.toScreen(o.x, o.y, size.width.toFloat(), size.height.toFloat())
                                    RemotePcLink.input.send(Event.MoveTo(x, y))
                                    RemotePcLink.input.send(Event.Click(Button.Right, Press.Tap))
                                },
                            )
                        },
                )
            } else if (ui.viewing) {
                PixelText("Waiting for the first picture…", PixelType.bodyMedium, p.onSurfaceVariant)
            } else {
                CircleBadge("screen_share", highlighted = false, size = 72.dp)
            }
        }
    }
}

// MARK: - Small building blocks

@Composable
private fun Section(title: String, content: @Composable ColumnScope.() -> Unit) {
    val p = LocalPixelPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        PixelText(title, PixelType.labelLarge, p.onSurfaceVariant)
        content()
    }
}

@Composable
private fun KeyRow(content: @Composable RowScope.() -> Unit) = LeftToRight {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp), content = content)
}

@Composable
private fun Key(label: String, modifier: Modifier = Modifier, description: String = label, on: Boolean = false, onClick: () -> Unit) {
    val p = LocalPixelPalette.current
    Box(
        modifier
            .height(48.dp)
            .pixelClickable(pressedScale = 0.94f, haptic = true, onClick = onClick)
            .drawBehind { drawRoundRect(if (on) p.strong else p.surfaceContainerHighest, cornerRadius = CornerRadius(16.dp.toPx())) }
            .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) { KeyText(label, if (on) p.onStrong else p.onSurface) }
}

/** As large as the text size asks for, as long as the whole word fits on its key. */
@Composable
private fun KeyText(label: String, color: Color) {
    val style = PixelType.labelLarge
    val smallest = with(LocalDensity.current) { 9.dp.toSp() }
    BasicText(
        label, Modifier.padding(horizontal = 6.dp), style.copy(color = color), maxLines = 1, softWrap = false,
        autoSize = TextAutoSize.StepBased(smallest, style.fontSize),
    )
}

@Composable
private fun PlayPauseKey(modifier: Modifier, onClick: () -> Unit) {
    val p = LocalPixelPalette.current
    Box(
        modifier
            .height(48.dp)
            .pixelClickable(pressedScale = 0.94f, haptic = true, onClick = onClick)
            .drawBehind { drawRoundRect(p.primaryContainer, cornerRadius = CornerRadius(24.dp.toPx())) }
            .semantics { contentDescription = "Play or pause" },
        contentAlignment = Alignment.Center,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            PixelIcon("play_arrow", tint = p.onPrimaryContainer, size = 22.dp, filled = true)
            PixelIcon("pause", tint = p.onPrimaryContainer, size = 22.dp, filled = true)
        }
    }
}
