package com.conduit.companion.ui

import com.conduit.companion.CompanionService
import com.conduit.companion.MediaKind
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.dp

fun linkLine(status: CompanionStatus): String = when (status.link) {
    LinkState.ConnectedWifi -> "Connected · Encrypted Wi-Fi"
    LinkState.ConnectedUsb -> "Connected · USB"
    LinkState.Waiting -> if (status.lanListening) "Waiting · USB or Wi-Fi" else "Waiting · USB"
    LinkState.Paused -> if (status.pauseMinutes != null) "Paused · ${status.pauseMinutes} min left" else "Paused · computer can't connect"
    LinkState.ServiceStopped -> "Conduit is off"
}

/** `5e6f7a8b…80d15db`: enough to recognise, short enough for one line. */
fun shortId(id: String): String = if (id.length <= 16) id else "${id.take(8)}…${id.takeLast(6)}"

/** Named routes opened over the tabs as full-screen sheets (see [CompanionApp]). */
object CompanionRoutes {
    /** Remote control of the paired computer: [com.conduit.companion.remotepc.RemotePcScreen]. */
    const val REMOTE_PC = "remote_pc"
}

@Composable
fun HomeScreen(
    status: CompanionStatus,
    actions: CompanionActions,
    onOpen: (Destination) -> Unit,
    onRoute: (String) -> Unit = {},
) {
    val p = LocalPixelPalette.current
    val feedback = LocalFeedback.current

    fun stopService() {
        feedback.ask(
            ConfirmRequest(
                "power_settings_new", "Turn off Conduit?",
                "Conduit stays off until you turn it back on here. Your computer can't restart it, even over USB, and won't get notifications meanwhile.",
                DialogAction("Turn off", PillRole.Destructive, actions::toggleService),
            ),
        )
    }

    Column(Modifier.fillMaxWidth().padding(top = 8.dp, start = 4.dp)) {
        PixelText("Conduit", PixelType.headlineMedium, p.onSurface)
        PixelText("Your phone and computer, together", PixelType.bodySmall, p.onSurfaceVariant)
    }

    HeroCard(status, actions, onOpen)

    LiveBanner(status, actions)

    // Setup progress: missing access is what most often blocks features on OriginOS.
    AnimatedVisibility(
        visible = status.attentionCount > 0,
        enter = fadeIn(PixelMotion.defaultEffects()) + expandVertically(PixelMotion.defaultSpatial()),
        exit = fadeOut(PixelMotion.fastEffects()) + shrinkVertically(PixelMotion.defaultSpatial()),
    ) {
        SetupProgressCard(status) { onOpen(Destination.Access) }
    }

    QuickActions(status, actions, onRoute)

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
                onDisabledClick = { feedback.showHint("Pair with your computer first, then Wi-Fi can be turned on.") },
            ) { actions.setWireless(!status.wirelessEnabled) }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            PixelQuickTile(
                "Call awareness", if (status.callAwareness) "On" else "Off", "call", status.callAwareness, Modifier.weight(1f),
                enabled = status.hasTelephony,
                onDisabledClick = { feedback.showHint("This device has no phone calls to share.") },
            ) { actions.setCallAwareness(!status.callAwareness) }
            PixelQuickTile(
                "Remote touch", if (inputOn) "On · while mirroring" else "Off · view only", "touch_app", inputOn, Modifier.weight(1f),
            ) {
                feedback.showHint(if (inputOn) "Turn off Conduit Input in Accessibility." else "Turn on Conduit Input in Accessibility.")
                actions.openAccess(AccessId.Input)
            }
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
                    LinkState.Waiting -> "Waiting for your computer"
                    LinkState.Paused -> status.pauseMinutes?.let { "Paused for $it more min" } ?: "Paused: new connections are refused"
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

/**
 * The connection at a glance, with the one thing to do next. A soft glow in the corner shifts
 * colour with the link state on the default effects spring (nothing animates at rest).
 */
@Composable
private fun HeroCard(status: CompanionStatus, actions: CompanionActions, onOpen: (Destination) -> Unit) {
    val p = LocalPixelPalette.current
    val feedback = LocalFeedback.current
    val glow = animateColorAsState(
        when {
            status.connected -> p.primary.copy(alpha = 0.30f)
            status.link == LinkState.Waiting -> p.primary.copy(alpha = 0.14f)
            else -> p.outline.copy(alpha = 0.12f)
        },
        PixelMotion.defaultEffects(), label = "glow",
    )
    val base = p.surfaceContainerHigh
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(32.dp))
            .drawBehind {
                drawRect(base)
                drawRect(
                    Brush.radialGradient(
                        listOf(glow.value, Color.Transparent),
                        center = Offset(size.width * 0.92f, 0f),
                        radius = size.maxDimension * 0.85f,
                    ),
                )
            }
            .padding(22.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            DeviceOrb(status.connected)
            Spacer(Modifier.width(14.dp))
            StatusChip(
                linkLine(status),
                dot = if (status.connected) p.primary else p.outline,
                pulsing = status.link == LinkState.Waiting,
                container = p.surfaceContainerLow,
            )
        }
        Spacer(Modifier.height(16.dp))
        AnimatedContent(
            targetState = heroTitle(status),
            transitionSpec = { fadeIn(PixelMotion.defaultEffects()).togetherWith(fadeOut(PixelMotion.fastEffects())) },
            label = "heroTitle",
        ) { title ->
            PixelText(title, PixelType.displaySmall, p.onSurface, maxLines = 2)
        }
        Spacer(Modifier.height(4.dp))
        PixelText(heroLine(status), PixelType.bodyMedium, p.onSurfaceVariant)
        Spacer(Modifier.height(20.dp))
        AnimatedContent(
            targetState = heroStage(status),
            transitionSpec = { fadeIn(PixelMotion.defaultEffects()).togetherWith(fadeOut(PixelMotion.fastEffects())) },
            label = "heroAction",
        ) { stage ->
            when (stage) {
                HeroStage.Off -> PixelPillButton("Turn on Conduit", icon = "power_settings_new", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::toggleService)
                HeroStage.Unpaired -> PixelPillButton("Pair with your computer", icon = "qr_code_scanner", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::scanQr)
                HeroStage.Waiting -> PixelPillButton("Connection options", icon = "link", role = PillRole.Tonal, height = 48.dp, fillWidth = true) { onOpen(Destination.Connect) }
                HeroStage.Paused -> PixelPillButton("Reconnect", icon = "play_arrow", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::resumeMac)
                HeroStage.PausedForAWhile -> Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    PixelPillButton("Reconnect now", icon = "play_arrow", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::resumeMac)
                    PixelPillButton("Stay disconnected…", icon = "link_off", role = PillRole.Surface, height = 44.dp, fillWidth = true) {
                        feedback.ask(
                            ConfirmRequest(
                                "link_off", "Stay disconnected?",
                                "${status.computerName ?: "Your computer"} can't connect until you tap Reconnect here. The pairing is kept.",
                                DialogAction("Confirm", PillRole.Destructive, actions::stayDisconnected),
                            ),
                        )
                    }
                }
                HeroStage.Connected -> PixelPillButton("Disconnect", icon = "link_off", role = PillRole.Surface, height = 44.dp, fillWidth = true) {
                    feedback.ask(
                        ConfirmRequest(
                            "link_off", "Disconnect ${status.computerName ?: "your computer"}?",
                            "It can reconnect by itself after 10 minutes, or as soon as you tap Reconnect. Notifications and clipboard sync pause until then.",
                            DialogAction("Disconnect", PillRole.Destructive, actions::disconnectMac),
                        ),
                    )
                }
            }
        }
    }
}

/** Round device badge whose ring sweeps closed when connected. */
@Composable
private fun DeviceOrb(connected: Boolean) {
    val p = LocalPixelPalette.current
    val ring = animateFloatAsState(if (connected) 1f else 0f, PixelMotion.defaultSpatial(), label = "ring")
    val ringColor = p.primary
    val track = p.outlineVariant
    Box(
        Modifier
            .size(52.dp)
            .drawBehind {
                val w = 3.dp.toPx()
                drawCircle(track, radius = size.minDimension / 2 - w / 2, style = Stroke(w))
                drawArc(
                    ringColor, startAngle = -90f, sweepAngle = 360f * ring.value.coerceIn(0f, 1f), useCenter = false,
                    topLeft = Offset(w / 2, w / 2),
                    size = Size(size.width - w, size.height - w),
                    style = Stroke(w, cap = StrokeCap.Round),
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        PixelMorphIcon(
            if (connected) "devices" else "desktop_windows",
            filled = connected,
            tint = if (connected) p.primary else p.onSurfaceVariant,
            size = 24.dp,
        )
    }
}

/** Something the computer is doing to this phone right now, with a way to stop it. */
@Composable
private fun LiveBanner(status: CompanionStatus, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    val live = liveActivity(status)
    AnimatedVisibility(
        visible = live != null,
        enter = fadeIn(PixelMotion.defaultEffects()) + expandVertically(PixelMotion.defaultSpatial()),
        exit = fadeOut(PixelMotion.fastEffects()) + shrinkVertically(PixelMotion.defaultSpatial()),
    ) {
        var last by remember { mutableStateOf(LiveActivity.Ringing) }
        if (live != null) last = live
        Row(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(24.dp))
                .drawBehind { drawRect(p.primaryContainer) }
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PulseDot(p.onPrimaryContainer, pulsing = true, size = 8.dp)
            Spacer(Modifier.width(8.dp))
            Column(Modifier.weight(1f)) {
                PixelText(last.title, PixelType.labelLarge, p.onPrimaryContainer)
                PixelText(last.detail, PixelType.bodySmall, p.onPrimaryContainer.copy(alpha = 0.8f))
            }
            when (last) {
                LiveActivity.Ringing -> PixelPillButton("Stop", icon = "close", role = PillRole.Surface, height = 36.dp, onClick = actions::stopRinging)
                LiveActivity.Camera -> PixelPillButton("Stop", icon = "close", role = PillRole.Surface, height = 36.dp, onClick = actions::stopCamera)
                LiveActivity.Mirror -> PixelIcon("screen_share", tint = p.onPrimaryContainer, size = 22.dp, filled = true)
            }
        }
    }
}

internal enum class LiveActivity(val title: String, val detail: String) {
    Ringing("Ringing this phone", "Your computer started Find My Phone"),
    Camera("Camera in use", "Streaming to your computer, encrypted"),
    Mirror("Screen is being shared", "Mirroring to your computer, encrypted"),
}

internal fun liveActivity(status: CompanionStatus): LiveActivity? = when {
    status.ringing -> LiveActivity.Ringing
    status.media == MediaKind.Camera -> LiveActivity.Camera
    status.media == MediaKind.Mirror -> LiveActivity.Mirror
    else -> null
}

@Composable
private fun SetupProgressCard(status: CompanionStatus, onClick: () -> Unit) {
    val p = LocalPixelPalette.current
    val total = status.access.size.coerceAtLeast(1)
    val fraction = animateFloatAsState(status.readyCount / total.toFloat(), PixelMotion.defaultSpatial(), label = "setup")
    val track = p.onSecondaryContainer.copy(alpha = 0.16f)
    val bar = p.onSecondaryContainer
    PixelGroupRow(SegmentPosition.Single, color = p.secondaryContainer, onClick = onClick) {
        CircleBadge("shield", highlighted = true, container = p.surfaceContainerLow)
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            val n = status.attentionCount
            PixelText(if (n == 1) "Finish setup · 1 step left" else "Finish setup · $n steps left", PixelType.labelLarge, p.onSecondaryContainer)
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(6.dp)
                    .drawBehind {
                        val r = CornerRadius(size.height / 2)
                        drawRoundRect(track, cornerRadius = r)
                        drawRoundRect(bar, size = size.copy(width = size.width * fraction.value.coerceIn(0f, 1f)), cornerRadius = r)
                    },
            )
            PixelText(
                "${status.readyCount} of ${status.access.size} allowed · step-by-step help inside",
                PixelType.bodySmall, p.onSecondaryContainer.copy(alpha = 0.8f),
            )
        }
        Spacer(Modifier.width(8.dp))
        PixelIcon("chevron_right", tint = p.onSecondaryContainer)
    }
}

/** A grid of things this phone can do with the computer. */
@Composable
private fun QuickActions(status: CompanionStatus, actions: CompanionActions, onRoute: (String) -> Unit) {
    val feedback = LocalFeedback.current
    val connected = status.connected
    val offline = { feedback.showHint("Connect to your computer first.") }
    val name = status.computerName ?: "your computer"
    val mirroring = status.media == MediaKind.Mirror
    val camera = status.media == MediaKind.Camera
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionLabel("Quick actions")
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ActionCard("Send files", "To $name", "upload_file", Modifier.weight(1f), enabled = connected, onDisabledClick = offline, onClick = actions::sendFiles)
            ActionCard("Send clipboard", "Copy here, paste there", "content_paste", Modifier.weight(1f), enabled = connected, onDisabledClick = offline, onClick = actions::sendClipboard)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ActionCard("Control PC", "Touchpad and keyboard", "devices", Modifier.weight(1f), highlight = true) {
                onRoute(CompanionRoutes.REMOTE_PC)
            }
            ActionCard("Screen mirror", if (mirroring) "Live now" else "Start from computer", "screen_share", Modifier.weight(1f), live = mirroring) {
                feedback.showHint(
                    if (mirroring) "Mirroring is live. Stop it from Android's screen-share chip or on the computer."
                    else "Open Conduit on the computer and choose Mirror. Android asks before sharing.",
                )
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ActionCard("Phone camera", if (camera) "Live · tap to stop" else "Webcam for computer", "photo_camera", Modifier.weight(1f), live = camera) {
                when {
                    camera -> actions.stopCamera()
                    !status.granted(AccessId.Camera) -> actions.openAccess(AccessId.Camera)
                    else -> feedback.showHint("Choose Phone Camera in Conduit on the computer to start it.")
                }
            }
            ActionCard("PC Mode", "Desktop on a big screen", "desktop_windows", Modifier.weight(1f)) {
                feedback.showHint("Start PC Mode from Conduit on the computer (USB the first time).")
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ActionCard(
                "Find my phone", if (status.ringing) "Ringing · tap to stop" else "Rung from computer",
                "notifications_active", Modifier.weight(1f), live = status.ringing,
            ) {
                if (status.ringing) actions.stopRinging()
                else feedback.showHint("Use Find My Phone in Conduit on the computer to ring this phone.")
            }
            ActionCard("Phone files", "Browse from computer", "folder_shared", Modifier.weight(1f)) {
                if (status.granted(AccessId.Files)) feedback.showHint("Open Conduit on the computer to browse this phone's files.")
                else actions.openAccess(AccessId.Files)
            }
        }
    }
}

/** Rounded action card: icon badge over a title and one supporting line. */
@Composable
private fun ActionCard(
    title: String,
    subtitle: String,
    icon: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    highlight: Boolean = false,
    live: Boolean = false,
    onDisabledClick: (() -> Unit)? = null,
    onClick: () -> Unit,
) {
    val p = LocalPixelPalette.current
    val active = highlight || live
    val fill = animateColorAsState(if (live) p.primaryContainer else p.surfaceContainerHigh, PixelMotion.defaultEffects(), label = "fill")
    val badge = if (active) p.primary else p.surfaceContainerLow
    val iconTint = if (active) p.onPrimary else p.onSurfaceVariant
    val fg = if (live) p.onPrimaryContainer else p.onSurface
    val fgVariant = if (live) p.onPrimaryContainer.copy(alpha = 0.8f) else p.onSurfaceVariant
    Column(
        modifier
            .heightIn(min = 112.dp)
            .pixelClickable(pressedScale = 0.96f, haptic = enabled) { if (enabled) onClick() else onDisabledClick?.invoke() }
            .graphicsLayer { alpha = if (enabled) 1f else 0.5f }
            .drawBehind { drawRoundRect(fill.value, cornerRadius = CornerRadius(24.dp.toPx())) }
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(Modifier.size(40.dp).drawBehind { drawCircle(badge) }, contentAlignment = Alignment.Center) {
            PixelIcon(icon, tint = iconTint, size = 20.dp, filled = active)
        }
        Column {
            PixelText(title, PixelType.labelLarge, fg, maxLines = 1)
            PixelText(subtitle, PixelType.labelSmall, fgVariant, maxLines = 2)
        }
    }
}

private enum class HeroStage { Off, Paused, PausedForAWhile, Unpaired, Waiting, Connected }

private fun heroStage(status: CompanionStatus) = when {
    status.link == LinkState.ServiceStopped -> HeroStage.Off
    status.link == LinkState.Paused -> if (status.pauseMinutes != null) HeroStage.PausedForAWhile else HeroStage.Paused
    status.connected -> HeroStage.Connected
    !status.paired -> HeroStage.Unpaired
    else -> HeroStage.Waiting
}

/** "Connected to <name>" when linked, otherwise the computer's name or a generic label. */
internal fun heroTitle(status: CompanionStatus): String = when {
    status.connected -> "Connected to ${status.computerName ?: "your computer"}"
    else -> status.computerLabel
}

internal fun heroLine(status: CompanionStatus): String = when (status.link) {
    LinkState.ConnectedWifi -> "Linked over encrypted Wi-Fi"
    LinkState.ConnectedUsb -> "Linked over USB"
    LinkState.Waiting -> if (status.paired) "Open Conduit on your computer, or plug in USB" else "Scan the QR code from Conduit on your computer"
    LinkState.Paused -> status.pauseMinutes?.let { "Disconnected by you. Your computer can reconnect in $it min" }
        ?: "Disconnected by you. Your computer can't reconnect until you tap Reconnect"
    LinkState.ServiceStopped -> "Turn Conduit on so your computer can connect"
}
