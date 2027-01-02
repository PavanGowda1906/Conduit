package com.conduit.companion.ui

import androidx.compose.ui.draw.rotate
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import com.conduit.companion.NsdAdvertiser
import com.conduit.companion.CompanionService
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.conduit.companion.PairingServerState
import kotlinx.coroutines.delay

@Composable
fun ConnectScreen(status: CompanionStatus, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    val feedback = LocalFeedback.current
    var menuOpen by remember { mutableStateOf(false) }
    val listeningNow = status.pairing is PairingServerState.Listening
    fun confirmBridgeOff() = feedback.ask(
        ConfirmRequest(
            "wifi_tethering", "Turn off ${Names.SCREEN_OVER_WIFI}?",
            "Phone windows on your computer that run over Wi-Fi close right away, and clipboard sync over Wi-Fi stops. Your computer can't turn it back on: turn it on here first, then in Conduit on your computer with the cable plugged in.",
            DialogAction("Turn off", PillRole.Destructive, actions::turnOffWirelessScrcpy),
        ),
    )
    fun confirmUnpair() = feedback.ask(unpairRequest(status.computerName, actions::unpair))
    ScreenHeader("Connect", "Pair with your computer and choose how it reaches this phone.") {
        Box {
            PixelIconButton("more_vert", "More pairing options") { menuOpen = true }
            PixelMenu(
                expanded = menuOpen,
                onDismiss = { menuOpen = false },
                items = buildList {
                    if (!listeningNow && status.paired) add(MenuItem("Pair again with a code", "key", onClick = actions::startCodePairing))
                    if (status.paired) add(MenuItem("Unpair", "link_off", destructive = true, onClick = ::confirmUnpair))
                },
            )
        }
    }

    // Pairing
    PixelCard(radius = 28.dp, padding = PaddingValues(20.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            CircleBadge("desktop_windows", highlighted = status.paired, size = 44.dp)
            Column(Modifier.weight(1f)) {
                PixelText(
                    if (status.paired) status.computerLabel else "Pair with your computer",
                    PixelType.titleLarge.upTo(32.dp), p.onSurface, maxLines = 3,
                )
                PixelText(
                    if (status.paired) "Paired" else "On the computer, open Conduit and choose Pair a phone.",
                    PixelType.bodySmall, p.onSurfaceVariant,
                )
            }
        }

        val listening = status.pairing as? PairingServerState.Listening
        AnimatedVisibility(
            visible = listening != null,
            enter = fadeIn(PixelMotion.defaultEffects()) + expandVertically(PixelMotion.defaultSpatial()),
            exit = fadeOut(PixelMotion.fastEffects()) + shrinkVertically(PixelMotion.defaultSpatial()),
        ) {
            listening?.let { PairingCodeBox(it, status.paired, actions) }
        }

        PairingEvent(status, onUnpair = ::confirmUnpair, onRefuse = actions::cancelPairing)

        Spacer(Modifier.size(16.dp))
        AnimatedContent(
            targetState = listening != null,
            transitionSpec = { fadeIn(PixelMotion.defaultEffects()).togetherWith(fadeOut(PixelMotion.fastEffects())) },
            label = "pairButtons",
        ) { isListening ->
            if (isListening) {
                PixelPillButton("Cancel pairing", icon = "close", role = PillRole.Tonal, fillWidth = true, onClick = actions::cancelPairing)
            } else {
                PixelPillButton(
                    if (status.paired) "Scan a new code" else "Scan the code",
                    icon = "qr_code_scanner",
                    role = if (status.paired) PillRole.Tonal else PillRole.Primary,
                    height = 52.dp, fillWidth = true, onClick = actions::scanQr,
                )
            }
        }
        if (!status.paired && !listeningNow) {
            Spacer(Modifier.size(8.dp))
            PixelPillButton("Pair another way", role = PillRole.Surface, height = 48.dp, fillWidth = true, onClick = actions::startCodePairing)
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel("Without a cable")
        PixelSegmentedGroup {
            PixelToggleRow(
                SegmentPosition.First, "wifi", Names.WIFI,
                "Your computer can connect on the same Wi-Fi or this phone's hotspot. Encrypted.",
                checked = status.wirelessEnabled,
                onCheckedChange = actions::setWireless,
                enabled = status.paired || status.wirelessEnabled,
                onDisabledClick = { feedback.showHint("Pair with your computer first, then Wi-Fi can be turned on.") },
            )
            PixelGroupRow(SegmentPosition.Last) {
                PixelText(wirelessLine(status), PixelType.bodySmall, p.onSurfaceVariant)
            }
        }
        // Its state, and the switch with which this phone cuts it off.
        PixelSegmentedGroup {
            PixelToggleRow(
                SegmentPosition.First, "wifi_tethering", Names.SCREEN_OVER_WIFI,
                "Your computer can show this phone's screen and apps without the cable.",
                checked = status.bridgeEnabled,
                onCheckedChange = { on -> if (on) actions.allowWirelessScrcpy() else confirmBridgeOff() },
                // Off by this phone's switch: only this phone turns it back on (F-18).
                enabled = status.bridgeEnabled || status.bridgeUserRevoked,
                onDisabledClick = {
                    feedback.showHint("Turn it on in Conduit's Settings on your computer, with the cable plugged in.")
                },
            )
            PixelGroupRow(SegmentPosition.Last) {
                PixelText(bridgeLine(status), PixelType.bodySmall, p.onSurfaceVariant)
            }
        }
    }

    ExpertDetails(status, actions)
}

/** What a person needs only to find a fault: closed until asked for. */
@Composable
private fun ExpertDetails(status: CompanionStatus, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    val feedback = LocalFeedback.current
    var open by remember { mutableStateOf(false) }
    val rows = if (open) expertDetails(status) else emptyList()
    PixelSegmentedGroup {
        PixelGroupRow(
            if (open) SegmentPosition.First else SegmentPosition.Single,
            Modifier.semantics { stateDescription = if (open) "Open" else "Closed" },
            onClick = { open = !open },
        ) {
            PixelText("Details for experts", PixelType.labelLarge, p.onSurface, Modifier.weight(1f))
            PixelIcon("chevron_right", tint = p.onSurfaceVariant, modifier = Modifier.rotate(if (open) -90f else 90f))
        }
        rows.forEachIndexed { i, (title, value) ->
            PixelGroupRow(SegmentPosition.of(i + 1, rows.size + 1)) {
                Column(Modifier.weight(1f)) {
                    PixelText(title, PixelType.labelMedium, p.onSurface)
                    PixelText(value, PixelType.bodySmall, p.onSurfaceVariant)
                }
                if (value == status.peerId) PixelIconButton("content_copy", "Copy pairing ID") {
                    actions.copyText("Conduit pairing ID", value, sensitive = false)
                    feedback.showHint("Pairing ID copied")
                }
            }
        }
    }
}

internal fun expertDetails(status: CompanionStatus): List<Pair<String, String>> = listOfNotNull(
    when (status.link) {
        LinkState.ConnectedWifi, LinkState.ConnectedEthernet -> "Protocol v3 (PFS, AEAD) over the network"
        LinkState.ConnectedUsb -> "adb forward over USB"
        LinkState.Waiting, LinkState.Paused, LinkState.ServiceStopped -> null
    }?.let { "Connection" to it },
    "Listening on" to when {
        status.link == LinkState.ServiceStopped -> "Nothing, Conduit is off"
        status.lanListening -> "Port ${CompanionService.PORT}, announced as ${NsdAdvertiser.SERVICE_TYPE.trimEnd('.')}"
        else -> "Port ${CompanionService.PORT}, for the cable only (127.0.0.1)"
    },
    "Network addresses" to status.localIps.joinToString(", ").ifEmpty { "None" },
    status.peerId?.let { "Pairing ID" to it },
    status.bridgeArmedPort?.let {
        Names.SCREEN_OVER_WIFI to "adb listens on port $it. Turning it off here cuts your computer off right away, but the port stays open until your computer turns it off (adb usb) or this phone restarts."
    },
)

/** The question before the pairing goes, the same after pairing by QR code and on the Connect page. */
internal fun unpairRequest(computer: String?, unpair: () -> Unit) = ConfirmRequest(
    "link_off", "Unpair ${computer ?: "this computer"}?",
    "It can't connect to this phone any more. To use it again, pair it again.",
    DialogAction("Unpair", PillRole.Destructive, unpair),
)

internal const val USB_DEBUGGING =
    "Turn on USB debugging: in Android's Settings › About phone, tap Build number (or the version) 7 times. The switch is then in Developer options."

/** Without the scanner it goes over the cable only: the computer reaches the code through USB debugging. */
internal fun cablePairingSteps(paired: Boolean) = listOfNotNull(
    USB_DEBUGGING,
    "Plug this phone into the computer and open Conduit there.",
    "Wait a moment: it often pairs by itself now.".takeUnless { paired },
    if (paired) "In Conduit there, choose Pair with a code and paste this code." else "If it doesn't, choose Pair with a code there and paste this code.",
)

internal fun bridgeLine(status: CompanionStatus): String {
    val port = status.bridgeArmedPort
    return when {
        !status.bridgeEnabled && status.bridgeUserRevoked -> "Off on this phone. Your computer can't turn it on until you do."
        !status.bridgeEnabled -> "Off. Your computer can turn it on while the cable is plugged in."
        port == null -> "On, but not ready: plug in the cable once. That is needed after every restart of this phone."
        status.bridgeSessions > 0 -> "On. Your computer is using it."
        else -> "On. Ready when your computer needs it."
    }
}

internal fun wirelessLine(status: CompanionStatus): String = when {
    !status.wirelessEnabled -> "Off. Your computer connects with the cable only."
    !status.paired -> "Pair with your computer first."
    status.link == LinkState.ServiceStopped -> "Works as soon as you turn Conduit on."
    status.link == LinkState.Paused -> status.pauseMinutes?.let { "Paused: your computer can reconnect in $it min." }
        ?: "Paused: your computer can't connect until you tap Reconnect on Home."
    status.lanListening -> "Ready. Your computer can connect."
    else -> "This phone isn't on Wi-Fi now. Join one, or turn on its hotspot."
}

@Composable
private fun PairingCodeBox(state: PairingServerState.Listening, paired: Boolean, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(state.expiresAtMs) {
        // One tick per second, aligned to the wall clock, only while the code is on screen.
        while (now < state.expiresAtMs) {
            delay(1000 - (System.currentTimeMillis() % 1000))
            now = System.currentTimeMillis()
        }
    }
    val remaining = (((state.expiresAtMs - now).coerceAtLeast(0) + 999) / 1000).toInt()
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1600)
            copied = false
        }
    }
    Column(
        Modifier
            .padding(top = 16.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(20.dp))
            .background(p.surfaceContainerLow)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val urgent = remaining <= 15
            Row(
                Modifier
                    .clip(CircleShape)
                    .background(if (urgent) p.errorContainer else p.primaryContainer)
                    .padding(horizontal = 12.dp, vertical = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                val fg = if (urgent) p.onErrorContainer else p.onPrimaryContainer
                PixelIcon("schedule", tint = fg, size = 14.dp, filled = true)
                RollingText(
                    "%d:%02d".format(remaining / 60, remaining % 60), PixelType.numeric(12, 600), fg, countsDown = true,
                    // R-74: one spoken value, not one node per rolling character.
                    modifier = Modifier.clearAndSetSemantics { contentDescription = A11yText.countdown(remaining) },
                )
            }
            PixelText("Pair with the cable", PixelType.labelLarge, p.onSurface)
        }
        Steps(*cablePairingSteps(paired).toTypedArray())
        SelectionContainer {
            PixelText(state.uri, PixelType.bodySmall.copy(fontFamily = FontFamily.Monospace), p.onSurface)
        }
        PixelPillButton(
            if (copied) "Copied" else "Copy code",
            icon = if (copied) "check" else "content_copy",
            role = PillRole.Primary,
        ) {
            actions.copyText("Conduit pairing code", state.uri, sensitive = true)
            copied = true
        }
    }
}

@Composable
private fun PairingEvent(status: CompanionStatus, onUnpair: () -> Unit, onRefuse: () -> Unit) {
    val p = LocalPixelPalette.current
    when (val s = status.pairing) {
        is PairingServerState.Completed -> Column(
            Modifier
                .padding(top = 16.dp)
                .fillMaxWidth()
                .clip(RoundedCornerShape(20.dp))
                .background(p.surfaceContainerLow)
                .padding(16.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PixelIcon("check_circle", tint = p.primary, filled = true)
                PixelText("Paired with ${s.peerName}", PixelType.titleMedium, p.onSurface, Modifier.weight(1f, fill = false), maxLines = 3)
            }
            SasCheck(s.sasCode, onUnpair)
        }
        is PairingServerState.AwaitingConfirm -> Column(
            Modifier
                .padding(top = 16.dp)
                .fillMaxWidth()
                .clip(RoundedCornerShape(20.dp))
                .background(p.surfaceContainerLow)
                .padding(16.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            val line = PixelType.bodyMedium.copy(textAlign = TextAlign.Center)
            PixelText("${s.peerName} wants to pair", PixelType.titleMedium, p.onSurface, maxLines = 3)
            PixelText("Your computer should show the same code:", line, p.onSurfaceVariant)
            SasCode(s.sasCode)
            PixelText("It gets no access until you click Codes match there.", line, p.onSurfaceVariant)
            PixelPillButton("Don't pair", icon = "close", height = 48.dp, onClick = onRefuse)
        }
        else -> {
            val message = when (s) {
                PairingServerState.FailedLocked -> UiText.pairingLocked()
                PairingServerState.Expired -> UiText.pairingExpired()
                PairingServerState.Cancelled -> "Pairing cancelled."
                else -> status.pairingError
            }
            if (message != null) {
                Row(
                    Modifier
                        .padding(top = 14.dp)
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(16.dp))
                        .background(p.surfaceContainerLow)
                        .padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    PixelIcon("info", tint = p.primary, size = 18.dp)
                    PixelText(message, PixelType.bodySmall, p.onSurfaceVariant)
                }
            }
        }
    }
}
