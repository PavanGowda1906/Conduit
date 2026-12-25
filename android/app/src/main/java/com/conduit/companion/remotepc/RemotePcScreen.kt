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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import com.conduit.companion.remotepc.RemotePcWire.Button
import com.conduit.companion.remotepc.RemotePcWire.Caps
import com.conduit.companion.remotepc.RemotePcWire.Event
import com.conduit.companion.remotepc.RemotePcWire.Media
import com.conduit.companion.remotepc.RemotePcWire.Mods
import com.conduit.companion.remotepc.RemotePcWire.Press
import com.conduit.companion.ui.CircleBadge
import com.conduit.companion.ui.LocalPixelPalette
import com.conduit.companion.ui.PillRole
import com.conduit.companion.ui.PixelCard
import com.conduit.companion.ui.PixelIcon
import com.conduit.companion.ui.PixelPillButton
import com.conduit.companion.ui.PixelSegmentedButtons
import com.conduit.companion.ui.PixelText
import com.conduit.companion.ui.PixelType
import com.conduit.companion.ui.pixelClickable
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlin.math.hypot

private enum class Pane(val label: String) { Touchpad("Touchpad"), Keyboard("Keys"), Media("Media"), Screen("Screen") }

/**
 * "Control PC": the phone as touchpad, keyboard, media / presentation remote and screen viewer
 * for the paired computer. Everything goes over the existing encrypted control tunnel; the
 * computer applies it only after its own user allowed this phone in its Settings, and it shows
 * that it is being controlled.
 *
 * Keep the name and the no-argument signature: `CompanionApp`'s route sheet calls it and draws
 * the title bar and close button.
 */
@Composable
fun RemotePcScreen() {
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
    // A computer that never answers is an older one, a Mac, or one without the feature.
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

    Column(
        Modifier.fillMaxSize().padding(horizontal = 16.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        StatusCard(ui, timedOut)
        PixelSegmentedButtons(
            options = Pane.entries.map { it to it.label },
            selected = pane,
            onSelect = { pane = it },
            enabled = ready,
        )
        Box(Modifier.weight(1f).fillMaxWidth()) {
            if (!ready) {
                Column(
                    Modifier.fillMaxSize(),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
                ) {
                    CircleBadge("desktop_windows", highlighted = false, size = 72.dp)
                    PixelText(
                        "The controls appear once the computer allows this phone.",
                        PixelType.bodyMedium,
                        p.onSurfaceVariant,
                    )
                    if (ui.connected) PixelPillButton("Check again", icon = "refresh", onClick = { RemotePcLink.retry() })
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

@Composable
private fun StatusCard(ui: RemotePcLink.Ui, timedOut: Boolean) {
    val p = LocalPixelPalette.current
    val s = ui.status
    val (title, body, on) = when {
        !ui.connected -> Triple("Not connected", "Connect to your computer from the Home page first.", false)
        s == null && timedOut -> Triple(
            "The computer did not answer",
            "Remote control needs Conduit for Linux on the computer, with \"Allow this phone to control this computer\" turned on in its Settings.",
            false,
        )
        s == null -> Triple("Asking the computer...", "", false)
        !s.enabled -> Triple("Not allowed on the computer", s.detail, false)
        else -> Triple(
            if (s.backend.isBlank()) "Ready" else "Ready · ${s.backend}",
            s.detail.ifBlank { "The computer shows that it is being controlled and can stop it at any time." },
            true,
        )
    }
    PixelCard(padding = PaddingValues(16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            CircleBadge(if (on) "desktop_windows" else "link_off", highlighted = on)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                PixelText(title, PixelType.titleMedium, p.onSurface, maxLines = 2)
                if (body.isNotBlank()) PixelText(body, PixelType.bodySmall, p.onSurfaceVariant, maxLines = 4)
            }
        }
    }
}

// MARK: - Touchpad

@Composable
private fun TouchpadPane(caps: Int) {
    val p = LocalPixelPalette.current
    val view = LocalView.current
    val density = LocalDensity.current.density
    var natural by remember { mutableStateOf(true) }
    var sensitivity by remember { mutableFloatStateOf(1f) }
    var dragging by remember { mutableStateOf(false) }
    val hasPointer = caps and Caps.POINTER != 0
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(
            Modifier
                .weight(1f)
                .fillMaxWidth()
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
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                PixelIcon("touch_app", tint = p.onSurfaceVariant, size = 36.dp)
                PixelText(
                    when {
                        !hasPointer -> "This computer cannot move its pointer from here."
                        dragging -> "Dragging · lift to drop"
                        else -> "One finger moves · tap clicks\nTwo-finger tap right-clicks · two fingers scroll\nHold still, then move to drag"
                    },
                    PixelType.bodySmall,
                    p.onSurfaceVariant,
                )
            }
        }
        Row(Modifier.fillMaxWidth().height(64.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            HoldButton("Left", Button.Left, Modifier.weight(1f))
            HoldButton("Middle", Button.Middle, Modifier.weight(0.6f))
            HoldButton("Right", Button.Right, Modifier.weight(1f))
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            PixelPillButton(
                if (natural) "Natural scrolling" else "Classic scrolling",
                modifier = Modifier.weight(1f),
                role = if (natural) PillRole.Primary else PillRole.Tonal,
                onClick = { natural = !natural },
            )
            PixelPillButton(
                "Speed ${"%.1f".format(sensitivity)}x",
                modifier = Modifier.weight(1f),
                onClick = { sensitivity = if (sensitivity >= 2f) 0.5f else sensitivity + 0.5f },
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
            .fillMaxWidth()
            .height(64.dp)
            .drawBehind {
                drawRoundRect(if (down) p.primaryContainer else p.surfaceContainerHighest, cornerRadius = CornerRadius(20.dp.toPx()))
            }
            .semantics { contentDescription = "$label mouse button" }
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
        PixelText(label, PixelType.labelLarge, if (down) p.onPrimaryContainer else p.onSurface)
    }
}

// MARK: - Keyboard

@Composable
private fun KeyboardPane(caps: Int) {
    val p = LocalPixelPalette.current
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
        Section("Hold for the next key") {
            KeyRow {
                listOf("Ctrl" to Mods.CTRL, "Alt" to Mods.ALT, "Shift" to Mods.SHIFT, "Super" to Mods.SUPER).forEach { (label, bit) ->
                    PixelPillButton(
                        label,
                        modifier = Modifier.weight(1f),
                        role = if (mods and bit != 0) PillRole.Primary else PillRole.Tonal,
                        onClick = { mods = mods xor bit },
                    )
                }
            }
        }
        Section("Keys") {
            KeyRow {
                Key("Esc", Modifier.weight(1f)) { sendKey(Keys.ESC) }
                Key("Tab", Modifier.weight(1f)) { sendKey(Keys.TAB) }
                Key("⌫", Modifier.weight(1f), "Backspace") { sendKey(Keys.BACKSPACE) }
                Key("Del", Modifier.weight(1f), "Delete") { sendKey(Keys.DELETE) }
                Key("Enter", Modifier.weight(1f)) { sendKey(Keys.ENTER) }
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
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for (n in 1..12) Key("F$n", Modifier.width(56.dp)) { sendKey(Keys.function(n)) }
                Key("PrtSc", Modifier.width(72.dp), "Print Screen") { sendKey(Keys.PRINT) }
            }
        }
        Section("Shortcuts") {
            val shortcuts = listOf(
                Triple("Copy", Keys.C, Mods.CTRL),
                Triple("Paste", Keys.V, Mods.CTRL),
                Triple("Cut", Keys.X, Mods.CTRL),
                Triple("Undo", Keys.Z, Mods.CTRL),
                Triple("Redo", Keys.Z, Mods.CTRL or Mods.SHIFT),
                Triple("Select all", Keys.A, Mods.CTRL),
                Triple("Save", Keys.S, Mods.CTRL),
                Triple("Find", Keys.F, Mods.CTRL),
                Triple("New tab", Keys.T, Mods.CTRL),
                Triple("Close tab", Keys.W, Mods.CTRL),
                Triple("Switch app", Keys.TAB, Mods.ALT),
                Triple("Close app", Keys.function(4), Mods.ALT),
            )
            shortcuts.chunked(3).forEach { row ->
                KeyRow {
                    row.forEach { (label, code, m) ->
                        Key(label, Modifier.weight(1f)) { RemotePcLink.input.send(Event.Key(code, Press.Tap, m)) }
                    }
                }
            }
            KeyRow {
                Key("Super", Modifier.weight(1f), "Super key") { sendKey(Keys.LEFTMETA) }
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
                Key("Stop", Modifier.weight(1f), "Stop playback") { media(Media.Stop) }
            }
        }
        Section("Presentation") {
            KeyRow {
                Key("Start", Modifier.weight(1f), "Start presentation") { key(Keys.F5) }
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
                    "Locking needs a screen locker on the computer (for example hyprlock or swaylock).",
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
            .height(120.dp)
            .pixelClickable(haptic = true, onClick = onClick)
            .drawBehind { drawRoundRect(p.secondaryContainer, cornerRadius = CornerRadius(28.dp.toPx())) }
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            PixelText(glyph, PixelType.displaySmall, p.onSecondaryContainer)
            PixelText(label, PixelType.labelMedium, p.onSecondaryContainer)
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
            "This computer cannot share its screen (it needs grim, a Wayland screenshot tool).",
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
                RemotePcLink.startView(maxEdge = maxOf(m.widthPixels, m.heightPixels).coerceIn(640, 1600), fps = 4, quality = 60)
            })
        }
        PixelText(
            when {
                !ui.viewing -> "The screen is sent only while this view is open, a few frames per second."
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
                PixelText("Waiting for the first frame...", PixelType.bodyMedium, p.onSurfaceVariant)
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
private fun KeyRow(content: @Composable RowScope.() -> Unit) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp), content = content)
}

@Composable
private fun Key(label: String, modifier: Modifier = Modifier, description: String = label, onClick: () -> Unit) {
    val p = LocalPixelPalette.current
    Box(
        modifier
            .height(48.dp)
            .pixelClickable(pressedScale = 0.94f, haptic = true, onClick = onClick)
            .drawBehind { drawRoundRect(p.surfaceContainerHighest, cornerRadius = CornerRadius(16.dp.toPx())) }
            .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        PixelText(label, PixelType.labelLarge, p.onSurface, maxLines = 1)
    }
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
