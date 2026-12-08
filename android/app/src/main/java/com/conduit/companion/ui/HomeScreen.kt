package com.conduit.companion.ui

import com.conduit.companion.CompanionService
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

fun linkLine(status: CompanionStatus): String = when (status.link) {
    LinkState.ConnectedWifi -> "Connected · Encrypted Wi-Fi"
    LinkState.ConnectedUsb -> "Connected · USB"
    LinkState.Waiting -> if (status.lanListening) "Waiting · USB or Wi-Fi" else "Waiting · USB"
    LinkState.Paused -> "Paused · Mac can't connect"
    LinkState.ServiceStopped -> "Conduit is off"
}

/** `5e6f7a8b…80d15db`: enough to recognise, short enough for one line. */
fun shortId(id: String): String = if (id.length <= 16) id else "${id.take(8)}…${id.takeLast(6)}"

@Composable
fun HomeScreen(status: CompanionStatus, actions: CompanionActions, onOpen: (Destination) -> Unit) {
    val p = LocalPixelPalette.current
    val feedback = LocalFeedback.current

    fun stopService() {
        feedback.ask(
            ConfirmRequest(
                "power_settings_new", "Turn off Conduit?",
                "Conduit stays off until you turn it back on here. Your Mac can't restart it, even over USB, and won't get notifications meanwhile.",
                DialogAction("Turn off", PillRole.Destructive, actions::toggleService),
            ),
        )
    }

    PixelText("Conduit", PixelType.titleMedium, p.onSurface, Modifier.padding(top = 8.dp, start = 4.dp))

    HeroCard(status, actions, onOpen)

    // Quick toggles: every tile is a real on/off switch and says which state it is in.
    val inputOn = status.granted(AccessId.Input)
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionLabel("Quick toggles")
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            val running = status.link != LinkState.ServiceStopped
            PixelQuickTile(
                "Conduit",
                when {
                    !running -> "Off · stays off"
                    status.link == LinkState.Paused -> "On · paused"
                    else -> "On · port ${CompanionService.PORT}"
                },
                "power_settings_new", running, Modifier.weight(1f),
            ) { if (running) stopService() else actions.toggleService() }
            PixelQuickTile(
                "Encrypted Wi-Fi",
                when {
                    !status.wirelessEnabled -> "Off · USB only"
                    status.link == LinkState.ServiceStopped -> "On · when Conduit is on"
                    status.link == LinkState.Paused -> "On · paused"
                    status.lanListening -> "On · listening"
                    else -> "On · waiting"
                },
                "wifi", status.wirelessEnabled, Modifier.weight(1f),
                enabled = status.paired || status.wirelessEnabled,
                onDisabledClick = { feedback.showHint("Pair with your Mac first, then Wi-Fi can be turned on.") },
            ) { actions.setWireless(!status.wirelessEnabled) }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            PixelQuickTile(
                "Call awareness", if (status.callAwareness) "On" else "Off", "call", status.callAwareness, Modifier.weight(1f),
                enabled = status.hasTelephony,
                onDisabledClick = { feedback.showHint("This device has no phone calls to share.") },
            ) { actions.setCallAwareness(!status.callAwareness) }
            PixelQuickTile(
                "Mac control", if (inputOn) "On · while mirroring" else "Off · view only", "touch_app", inputOn, Modifier.weight(1f),
            ) {
                feedback.showHint(if (inputOn) "Turn off Conduit Input in Accessibility." else "Turn on Conduit Input in Accessibility.")
                actions.openAccess(AccessId.Input)
            }
        }
    }

    // Setup reminder
    AnimatedVisibility(
        visible = status.attentionCount > 0,
        enter = fadeIn(PixelMotion.defaultEffects()) + expandVertically(PixelMotion.defaultSpatial()),
        exit = fadeOut(PixelMotion.fastEffects()) + shrinkVertically(PixelMotion.defaultSpatial()),
    ) {
        PixelGroupRow(SegmentPosition.Single, color = p.secondaryContainer, onClick = { onOpen(Destination.Access) }) {
            CircleBadge("shield", highlighted = true, container = p.surfaceContainerLow)
            Spacer(Modifier.width(14.dp))
            Column(Modifier.weight(1f)) {
                val n = status.attentionCount
                PixelText(if (n == 1) "1 permission needs attention" else "$n permissions need attention", PixelType.labelLarge, p.onSecondaryContainer)
                PixelText("Tap to review what your Mac can't do yet", PixelType.bodySmall, p.onSecondaryContainer.copy(alpha = 0.8f))
            }
            PixelIcon("chevron_right", tint = p.onSecondaryContainer)
        }
    }

    // Connection details
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel("Connection")
        PixelSegmentedGroup {
            DetailRow(
                SegmentPosition.First, "hub", "Route",
                when (status.link) {
                    LinkState.ConnectedWifi -> "Encrypted Wi-Fi · Protocol v3 PFS + AEAD"
                    LinkState.ConnectedUsb -> "USB tunnel through adb"
                    LinkState.Waiting -> "Waiting for your Mac"
                    LinkState.Paused -> "Paused: new connections are refused"
                    LinkState.ServiceStopped -> "Conduit is off"
                },
            )
            DetailRow(
                SegmentPosition.Middle, "wifi_tethering", "Wi-Fi addresses",
                status.localIps.joinToString(", ").ifEmpty { "No Wi-Fi or hotspot address" },
            )
            val peer = status.peerId
            if (peer != null) {
                PixelGroupRow(SegmentPosition.Last, onClick = {
                    actions.copyText("Conduit pairing ID", peer, sensitive = false)
                    feedback.showHint("Pairing ID copied")
                }) {
                    PixelIcon("key", tint = p.onSurfaceVariant, size = 20.dp)
                    Spacer(Modifier.width(14.dp))
                    Column(Modifier.weight(1f)) {
                        PixelText("Pairing ID", PixelType.labelLarge, p.onSurface)
                        PixelText(shortId(peer), PixelType.numeric(12), p.onSurfaceVariant, maxLines = 1)
                    }
                    PixelIcon("content_copy", tint = p.onSurfaceVariant, size = 18.dp)
                }
            } else {
                DetailRow(SegmentPosition.Last, "key", "Pairing", "Not paired")
            }
        }
    }
}

@Composable
private fun DetailRow(position: SegmentPosition, icon: String, title: String, value: String) {
    val p = LocalPixelPalette.current
    PixelGroupRow(position) {
        PixelIcon(icon, tint = p.onSurfaceVariant, size = 20.dp)
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            PixelText(title, PixelType.labelLarge, p.onSurface)
            PixelText(value, PixelType.bodySmall, p.onSurfaceVariant)
        }
    }
}

/** The connection at a glance, with the one thing to do next. */
@Composable
private fun HeroCard(status: CompanionStatus, actions: CompanionActions, onOpen: (Destination) -> Unit) {
    val p = LocalPixelPalette.current
    val feedback = LocalFeedback.current
    PixelCard(radius = 28.dp, padding = PaddingValues(20.dp)) {
        StatusChip(
            linkLine(status),
            dot = if (status.connected) p.primary else p.outline,
            pulsing = status.link == LinkState.Waiting,
            container = p.surfaceContainerLow,
        )
        Spacer(Modifier.height(14.dp))
        PixelText(
            status.macName ?: if (status.paired) "Your Mac" else "No Mac yet",
            PixelType.displaySmall, p.onSurface, maxLines = 1,
        )
        Spacer(Modifier.height(4.dp))
        PixelText(heroLine(status), PixelType.bodyMedium, p.onSurfaceVariant)
        Spacer(Modifier.height(18.dp))
        AnimatedContent(
            targetState = heroStage(status),
            transitionSpec = { fadeIn(PixelMotion.defaultEffects()).togetherWith(fadeOut(PixelMotion.fastEffects())) },
            label = "heroAction",
        ) { stage ->
            when (stage) {
                HeroStage.Off -> PixelPillButton("Turn on Conduit", icon = "power_settings_new", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::toggleService)
                HeroStage.Unpaired -> PixelPillButton("Pair with your Mac", icon = "qr_code_scanner", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::scanQr)
                HeroStage.Waiting -> PixelPillButton("Connection options", icon = "link", role = PillRole.Tonal, height = 48.dp, fillWidth = true) { onOpen(Destination.Connect) }
                HeroStage.Paused -> PixelPillButton("Reconnect", icon = "play_arrow", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::resumeMac)
                HeroStage.Connected -> Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        PixelPillButton("Send files", Modifier.weight(1f), icon = "upload_file", role = PillRole.Primary, height = 48.dp, fillWidth = true) {
                            actions.sendFiles()
                        }
                        PixelPillButton("Send clipboard", Modifier.weight(1f), icon = "content_paste", role = PillRole.Tonal, height = 48.dp, fillWidth = true) {
                            actions.sendClipboard()
                        }
                    }
                    PixelPillButton("Disconnect", icon = "link_off", role = PillRole.Tonal, height = 44.dp, fillWidth = true) {
                        feedback.ask(
                            ConfirmRequest(
                                "link_off", "Disconnect your Mac?",
                                "Your Mac stays disconnected until you tap Reconnect here. Notifications and clipboard sync pause until then.",
                                DialogAction("Disconnect", PillRole.Destructive, actions::disconnectMac),
                            ),
                        )
                    }
                }
            }
        }
    }
}

private enum class HeroStage { Off, Paused, Unpaired, Waiting, Connected }

private fun heroStage(status: CompanionStatus) = when {
    status.link == LinkState.ServiceStopped -> HeroStage.Off
    status.link == LinkState.Paused -> HeroStage.Paused
    status.connected -> HeroStage.Connected
    !status.paired -> HeroStage.Unpaired
    else -> HeroStage.Waiting
}

private fun heroLine(status: CompanionStatus): String = when (status.link) {
    LinkState.ConnectedWifi -> "Linked over encrypted Wi-Fi"
    LinkState.ConnectedUsb -> "Linked over USB"
    LinkState.Waiting -> if (status.paired) "Open Conduit on your Mac, or plug in USB" else "Scan the QR code from Conduit on your Mac"
    LinkState.Paused -> "Disconnected by you. Your Mac can't reconnect until you tap Reconnect"
    LinkState.ServiceStopped -> "Turn Conduit on so your Mac can connect"
}
