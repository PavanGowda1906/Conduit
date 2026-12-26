package com.conduit.companion.ui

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
            "wifi_tethering", "Turn off Wireless scrcpy?",
            "Your computer's scrcpy windows and clipboard sync over Wi-Fi stop right away, and your computer can't turn it back on. To use it again, turn it on here, then arm it from Conduit on your computer with the cable plugged in.",
            DialogAction("Turn off", PillRole.Destructive, actions::turnOffWirelessScrcpy),
        ),
    )
    fun confirmUnpair() = feedback.ask(
        ConfirmRequest(
            "link_off", "Unpair ${status.computerName ?: "this computer"}?",
            "The encryption key is deleted on this phone. You'll need to scan the computer's QR code again to reconnect over Wi-Fi.",
            DialogAction("Unpair", PillRole.Destructive, actions::unpair),
        ),
    )
    ScreenHeader("Connect", "Pair with your computer and choose how it reaches this phone.") {
        Box {
            PixelIconButton("more_vert", "More pairing options") { menuOpen = true }
            PixelMenu(
                expanded = menuOpen,
                onDismiss = { menuOpen = false },
                items = buildList {
                    if (!listeningNow) {
                        add(MenuItem(if (status.paired) "Rotate key with code" else "Pair with a code", "key", onClick = actions::startCodePairing))
                    }
                    status.peerId?.let { id ->
                        add(MenuItem("Copy pairing ID", "content_copy") {
                            actions.copyText("Conduit pairing ID", id, sensitive = false)
                            feedback.showHint("Pairing ID copied")
                        })
                    }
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
                    if (status.paired) status.computerName ?: "Paired computer" else "No computer paired",
                    PixelType.titleLarge, p.onSurface, maxLines = 1,
                )
                PixelText(
                    status.peerId?.let { "Paired · ID ${shortId(it)}" } ?: "Scan the QR code from Conduit on your computer",
                    PixelType.bodySmall, p.onSurfaceVariant, maxLines = 1,
                )
            }
        }

        val listening = status.pairing as? PairingServerState.Listening
        AnimatedVisibility(
            visible = listening != null,
            enter = fadeIn(PixelMotion.defaultEffects()) + expandVertically(PixelMotion.defaultSpatial()),
            exit = fadeOut(PixelMotion.fastEffects()) + shrinkVertically(PixelMotion.defaultSpatial()),
        ) {
            listening?.let { PairingCodeBox(it, actions) }
        }

        PairingEvent(status)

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
                    if (status.paired) "Pair again with QR" else "Scan QR code",
                    icon = "qr_code_scanner",
                    role = if (status.paired) PillRole.Tonal else PillRole.Primary,
                    height = 52.dp, fillWidth = true, onClick = actions::scanQr,
                )
            }
        }
    }

    // Wireless
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel("Wireless")
        PixelSegmentedGroup {
            PixelToggleRow(
                SegmentPosition.First, "wifi", "Encrypted Wi-Fi & Hotspot",
                "Your computer can connect over shared Wi-Fi or this phone's hotspot, without a cable.",
                checked = status.wirelessEnabled,
                onCheckedChange = actions::setWireless,
                enabled = status.paired || status.wirelessEnabled,
                onDisabledClick = { feedback.showHint("Pair with your computer first, then Wi-Fi can be turned on.") },
            )
            PixelGroupRow(SegmentPosition.Last) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    PixelText(wirelessLine(status), PixelType.bodySmall, p.onSurfaceVariant)
                    if (status.localIps.isNotEmpty()) {
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            status.localIps.take(3).forEach { ip ->
                                Box(Modifier.clip(CircleShape).background(p.surfaceContainerLow).padding(horizontal = 10.dp, vertical = 4.dp)) {
                                    PixelText(ip, PixelType.numeric(12), p.onSurface)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Wireless scrcpy: status and the phone-side kill switch
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel("Wireless scrcpy")
        PixelSegmentedGroup {
            PixelToggleRow(
                SegmentPosition.First, "wifi_tethering", "Wireless scrcpy",
                bridgeLine(status),
                checked = status.bridgeEnabled,
                onCheckedChange = { on -> if (on) actions.allowWirelessScrcpy() else confirmBridgeOff() },
                // Off by this phone's switch: only this phone turns it back on (F-18).
                enabled = status.bridgeEnabled || status.bridgeUserRevoked,
                onDisabledClick = {
                    feedback.showHint("Turn it on from Conduit on your computer (Settings › Wireless scrcpy) with the cable plugged in.")
                },
            )
            PixelGroupRow(SegmentPosition.Last) {
                PixelText(
                    "Turning it off here immediately drops active and new bridge connections from your computer. " +
                        "adb's TCP port stays open until your computer disarms it (adb usb) or this phone restarts.",
                    PixelType.bodySmall, p.onSurfaceVariant,
                )
            }
        }
    }
}

private fun bridgeLine(status: CompanionStatus): String {
    val port = status.bridgeArmedPort
    return when {
        !status.bridgeEnabled && status.bridgeUserRevoked -> "Off on this phone. Your computer can't turn it on until you do."
        !status.bridgeEnabled -> "Off. Your computer can turn it on while plugged in."
        port == null -> "On · waiting for your computer to arm it over USB (needed once after every restart)."
        status.bridgeSessions > 0 -> "On · forwarding to adb on port $port · your computer is connected"
        else -> "On · forwarding to adb on port $port"
    }
}

private fun wirelessLine(status: CompanionStatus): String = when {
    !status.wirelessEnabled -> "Off: your computer connects over USB only (127.0.0.1:${CompanionService.PORT})."
    !status.paired -> "Pair with your computer before Wi-Fi connections are accepted."
    status.link == LinkState.ServiceStopped -> "Turn Conduit on to listen on Wi-Fi."
    status.link == LinkState.Paused -> status.pauseMinutes?.let { "Paused: your computer can reconnect in $it min." }
        ?: "Paused: your computer can't connect until you tap Reconnect on Home."
    status.lanListening -> "Listening on port ${CompanionService.PORT} as ${NsdAdvertiser.SERVICE_TYPE.trimEnd('.')}."
    else -> "Waiting for a Wi-Fi or hotspot address."
}

@Composable
private fun PairingCodeBox(state: PairingServerState.Listening, actions: CompanionActions) {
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
            PixelText("Paste this code in Conduit on your computer", PixelType.labelMedium, p.onSurfaceVariant)
        }
        SelectionContainer {
            PixelText(state.uri, PixelType.bodySmall.copy(fontFamily = FontFamily.Monospace), p.onSurface)
        }
        PixelPillButton(
            if (copied) "Copied" else "Copy code",
            icon = if (copied) "check" else "content_copy",
            role = PillRole.Primary,
            height = 44.dp,
        ) {
            actions.copyText("Conduit pairing code", state.uri, sensitive = true)
            copied = true
        }
    }
}

@Composable
private fun PairingEvent(status: CompanionStatus) {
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
                PixelText("Paired with ${s.peerName}", PixelType.titleMedium, p.onSurface, maxLines = 1)
            }
            PixelText("Confirm this security code matches your computer", PixelType.labelMedium, p.onSurfaceVariant)
            SasCode(s.sasCode)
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
