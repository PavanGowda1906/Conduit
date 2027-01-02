package com.conduit.companion.ui

import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.LayoutDirection
import com.conduit.companion.MediaKind
import com.conduit.companion.PhoneSurface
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
import androidx.compose.foundation.layout.PaddingValues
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.dp

fun linkLine(status: CompanionStatus): String = when (status.link) {
    LinkState.ConnectedWifi -> "Connected · Wi-Fi"
    LinkState.ConnectedEthernet -> "Connected · Ethernet"
    LinkState.ConnectedUsb -> "Connected · Cable"
    LinkState.Waiting -> if (status.lanListening) "Waiting · Cable or Wi-Fi" else "Waiting · Cable"
    LinkState.Paused -> if (status.pauseMinutes != null) "Paused · ${status.pauseMinutes} min left" else "Paused · computer can't connect"
    LinkState.ServiceStopped -> "Conduit is off"
}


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
                "Conduit stays off until you turn it back on here. Your computer can't restart it, even with the cable, and won't get notifications meanwhile.",
                DialogAction("Turn off", PillRole.Destructive, actions::toggleService),
            ),
        )
    }

    Column(Modifier.fillMaxWidth().padding(top = 8.dp, start = 4.dp)) {
        PixelText("Conduit", PixelType.headlineMedium, p.onSurface)
        PixelText("Your phone and computer, together", PixelType.bodySmall, p.onSurfaceVariant)
    }

    val first = heroStage(status) == HeroStage.Unpaired
    if (first) PairCard(actions, onOpen) else HeroCard(status, actions, onOpen)

    LiveBanner(status, actions)

    // Setup progress: missing access is what most often blocks features on OriginOS.
    AnimatedVisibility(
        visible = status.attentionCount > 0,
        enter = fadeIn(PixelMotion.defaultEffects()) + expandVertically(PixelMotion.defaultSpatial()),
        exit = fadeOut(PixelMotion.fastEffects()) + shrinkVertically(PixelMotion.defaultSpatial()),
    ) {
        SetupProgressCard(status) { onOpen(Destination.Access) }
    }

    if (first) {
        PixelText(
            "Conduit brings this phone's alerts, files, calls and screen to your computer. They go straight from one to the other, without an account.",
            PixelType.bodyMedium, p.onSurfaceVariant, Modifier.padding(horizontal = 4.dp),
        )
        // After an unpairing it still runs, and the tile that turns it off isn't here.
        if (status.link != LinkState.ServiceStopped) {
            PixelPillButton("Turn off Conduit", icon = "power_settings_new", role = PillRole.Surface, height = 48.dp, onClick = ::stopService)
        }
        return
    }

    QuickActions(status, actions, onRoute)

    // Quick toggles: every tile is a real on/off switch and says which state it is in.
    val inputOn = status.granted(AccessId.Input)
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionLabel("Quick toggles")
        TilePair({
            val running = status.link != LinkState.ServiceStopped
            PixelQuickTile(
                "Conduit",
                when {
                    !running -> "Off"
                    status.link == LinkState.Paused -> "On · paused"
                    else -> "On"
                },
                "power_settings_new", running, it,
            ) { if (running) stopService() else actions.toggleService() }
        }, {
            PixelQuickTile(
                Names.WIFI,
                when {
                    !status.wirelessEnabled -> "Off · cable only"
                    status.link == LinkState.ServiceStopped -> "On · when Conduit is on"
                    status.link == LinkState.Paused -> "On · paused"
                    status.lanListening -> "On"
                    else -> "On · waiting"
                },
                "wifi", status.wirelessEnabled, it,
                enabled = status.paired || status.wirelessEnabled,
                onDisabledClick = { feedback.showHint("Pair with your computer first, then Wi-Fi can be turned on.") },
            ) { actions.setWireless(!status.wirelessEnabled) }
        })
        TilePair({
            PixelQuickTile(
                Names.CALLS, if (status.callAwareness) "On" else "Off", "call", status.callAwareness, it,
                enabled = status.hasTelephony,
                onDisabledClick = { feedback.showHint("This device has no phone calls to share.") },
            ) { actions.setCallAwareness(!status.callAwareness) }
        }, {
            PixelQuickTile(
                Names.CONTROL_FROM, if (inputOn) "On" else "Off · view only", "touch_app", inputOn, it,
            ) {
                feedback.showHint("In the list, choose “Conduit Input” and switch it ${if (inputOn) "off" else "on"}.")
                actions.openAccess(AccessId.Input)
            }
        })
    }

}

/** Without a computer there is one thing to do. Pairing turns Conduit on by itself. */
@Composable
private fun PairCard(actions: CompanionActions, onOpen: (Destination) -> Unit) {
    val p = LocalPixelPalette.current
    PixelCard(radius = 28.dp, padding = PaddingValues(20.dp)) {
        PixelText("Pair with your computer", PixelType.displaySmall, p.onSurface)
        Spacer(Modifier.height(8.dp))
        PixelText("On the computer, open Conduit and choose Pair a phone.", PixelType.bodyMedium, p.onSurfaceVariant)
        Spacer(Modifier.height(20.dp))
        PixelPillButton("Scan the code", icon = "qr_code_scanner", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::scanQr)
        Spacer(Modifier.height(8.dp))
        PixelPillButton("Pair another way", role = PillRole.Surface, height = 48.dp, fillWidth = true) {
            onOpen(Destination.Connect)
            actions.startCodePairing()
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
        AnimatedContent(
            targetState = heroTitle(status),
            transitionSpec = { fadeIn(PixelMotion.defaultEffects()).togetherWith(fadeOut(PixelMotion.fastEffects())) },
            label = "heroTitle",
        ) { title ->
            PixelText(title, PixelType.displaySmall.upTo(48.dp), p.onSurface, maxLines = 4)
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
                HeroStage.Unpaired -> Unit
                HeroStage.Waiting -> PixelPillButton("Connection options", icon = "link", role = PillRole.Tonal, height = 48.dp, fillWidth = true) { onOpen(Destination.Connect) }
                HeroStage.Paused -> PixelPillButton("Reconnect", icon = "play_arrow", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::resumeMac)
                HeroStage.PausedForAWhile -> Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    PixelPillButton("Reconnect now", icon = "play_arrow", role = PillRole.Primary, height = 52.dp, fillWidth = true, onClick = actions::resumeMac)
                    PixelPillButton("Stay disconnected…", icon = "link_off", role = PillRole.Surface, fillWidth = true) {
                        feedback.ask(
                            ConfirmRequest(
                                "link_off", "Stay disconnected?",
                                "${status.computerName ?: "Your computer"} can't connect until you tap Reconnect here. The pairing is kept.",
                                DialogAction("Confirm", PillRole.Destructive, actions::stayDisconnected),
                            ),
                        )
                    }
                }
                HeroStage.Connected -> PixelPillButton("Disconnect", icon = "link_off", role = PillRole.Surface, fillWidth = true) {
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
                LiveActivity.Ringing -> PixelPillButton("Stop", icon = "close", role = PillRole.Surface, onClick = actions::stopRinging)
                LiveActivity.Camera -> {
                    otherLens(status)?.let {
                        SwitchCameraButton(it, actions)
                        Spacer(Modifier.width(8.dp))
                    }
                    PixelPillButton("Stop", icon = "close", role = PillRole.Surface) {
                        if (status.media == MediaKind.Camera) actions.stopCamera() else actions.showOnComputer(PhoneSurface.Camera, false)
                    }
                }
                LiveActivity.Mirror -> PixelIcon("screen_share", tint = p.onPrimaryContainer, size = 22.dp, filled = true)
            }
        }
    }
}

internal enum class LiveActivity(val title: String, val detail: String) {
    Ringing("Ringing this phone", "Your computer is ringing it"),
    Camera("Camera in use", "Shown on your computer"),
    Mirror("Screen is being shared", "Your computer shows it, encrypted"),
}

internal fun liveActivity(status: CompanionStatus): LiveActivity? = when {
    status.ringing -> LiveActivity.Ringing
    status.media == MediaKind.Camera -> LiveActivity.Camera
    // Shown by the computer's own way to the phone, which this app has no part in.
    status.connected && status.surfaces?.running?.contains(PhoneSurface.Camera) == true -> LiveActivity.Camera
    status.media == MediaKind.Mirror -> LiveActivity.Mirror
    else -> null
}

@Composable
private fun SetupProgressCard(status: CompanionStatus, onClick: () -> Unit) {
    val p = LocalPixelPalette.current
    val total = status.required.size
    val ready = total - status.attentionCount
    val fraction = animateFloatAsState(ready / total.coerceAtLeast(1).toFloat(), PixelMotion.defaultSpatial(), label = "setup")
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
                        val done = size.width * fraction.value.coerceIn(0f, 1f)
                        val left = if (layoutDirection == LayoutDirection.Rtl) size.width - done else 0f
                        drawRoundRect(bar, topLeft = Offset(left, 0f), size = size.copy(width = done), cornerRadius = r)
                    },
            )
            PixelText(
                "$ready of $total allowed · step-by-step help inside",
                PixelType.bodySmall, p.onSecondaryContainer.copy(alpha = 0.8f),
            )
        }
        Spacer(Modifier.width(8.dp))
        PixelIcon("chevron_right", tint = p.onSecondaryContainer)
    }
}

/** Things to do with the computer from here: every tile does something when tapped. */
@Composable
private fun QuickActions(status: CompanionStatus, actions: CompanionActions, onRoute: (String) -> Unit) {
    val feedback = LocalFeedback.current
    val connected = status.connected
    val offline = { feedback.showHint("Connect to your computer first.") }
    val name = status.computerName ?: "your computer"
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionLabel("Quick actions")
        TilePair(
            { ActionCard("Send files", "To $name", "upload_file", it, enabled = connected, onDisabledClick = offline, onClick = actions::sendFiles) },
            { ActionCard("Send clipboard", "Copy here, paste there", "content_paste", it, enabled = connected, onDisabledClick = offline, onClick = actions::sendClipboard) },
        )
        TilePair(
            {
                ActionCard(Names.CONTROL_COMPUTER, "Touchpad and keyboard", "devices", it, enabled = connected, onDisabledClick = offline) {
                    onRoute(CompanionRoutes.REMOTE_PC)
                }
            },
            { SurfaceCard("Phone screen", "screen_share", PhoneSurface.Mirror, status, actions, it) },
        )
        TilePair(
            { SurfaceCard("PC Mode", "desktop_windows", PhoneSurface.PcMode, status, actions, it) },
            { SurfaceCard("Phone camera", "photo_camera", PhoneSurface.Camera, status, actions, it) },
        )
    }
}

/** Two tiles of the same height side by side, or one below the other ([oneColumn]). */
@Composable
private fun TilePair(first: @Composable (Modifier) -> Unit, second: @Composable (Modifier) -> Unit) {
    if (oneColumn) {
        first(Modifier.fillMaxWidth())
        second(Modifier.fillMaxWidth())
    } else Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        first(Modifier.weight(1f).fillMaxHeight())
        second(Modifier.weight(1f).fillMaxHeight())
    }
}

/** Rounded action card: icon badge over a title and one supporting line. */
@Composable
internal fun ActionCard(
    title: String,
    subtitle: String,
    icon: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    live: Boolean = false,
    onDisabledClick: (() -> Unit)? = null,
    onClick: () -> Unit,
) {
    val p = LocalPixelPalette.current
    val fill = animateColorAsState(if (live) p.primaryContainer else p.surfaceContainerHigh, PixelMotion.defaultEffects(), label = "fill")
    val badge = if (live) p.primary else p.surfaceContainerLow
    val iconTint = if (live) p.onPrimary else p.onSurfaceVariant
    val fg = if (live) p.onPrimaryContainer else p.onSurface
    val fgVariant = if (live) p.onPrimaryContainer.copy(alpha = 0.8f) else p.onSurfaceVariant
    val tile = modifier
        .pixelClickable(pressedScale = 0.96f, haptic = enabled) { if (enabled) onClick() else onDisabledClick?.invoke() }
        .graphicsLayer { alpha = if (enabled) 1f else 0.5f }
        .drawBehind { drawRoundRect(fill.value, cornerRadius = CornerRadius(24.dp.toPx())) }
        .padding(16.dp)
    val sign = @Composable {
        Box(Modifier.size(40.dp).drawBehind { drawCircle(badge) }, contentAlignment = Alignment.Center) {
            PixelIcon(icon, tint = iconTint, size = 20.dp, filled = live)
        }
    }
    val words = @Composable {
        Column {
            PixelText(title, PixelType.labelLarge, fg)
            PixelText(subtitle, PixelType.labelSmall, fgVariant)
        }
    }
    if (oneColumn) Row(tile, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        sign()
        words()
    } else Column(tile.heightIn(min = 80.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        sign()
        words()
    }
}

internal enum class HeroStage { Unpaired, Off, Paused, PausedForAWhile, Waiting, Connected }

/** What Home and the round button beside the tabs offer. Without a computer that is always the pairing, also while Conduit is off. */
internal fun heroStage(status: CompanionStatus) = when {
    !status.paired -> HeroStage.Unpaired
    status.link == LinkState.ServiceStopped -> HeroStage.Off
    status.link == LinkState.Paused -> if (status.pauseMinutes != null) HeroStage.PausedForAWhile else HeroStage.Paused
    status.connected -> HeroStage.Connected
    else -> HeroStage.Waiting
}

/** "Connected to <name>" when linked, otherwise the computer's name or a generic label. */
internal fun heroTitle(status: CompanionStatus): String = when {
    status.connected -> "Connected to ${status.computerName ?: "your computer"}"
    else -> status.computerLabel
}

internal fun heroLine(status: CompanionStatus): String = when (status.link) {
    LinkState.ConnectedWifi -> "Linked over encrypted Wi-Fi"
    LinkState.ConnectedEthernet -> "Linked over encrypted Ethernet"
    LinkState.ConnectedUsb -> "Linked by cable"
    LinkState.Waiting -> "Open Conduit on your computer, or plug in the cable"
    LinkState.Paused -> status.pauseMinutes?.let { "Disconnected by you. Your computer can reconnect in $it min" }
        ?: "Disconnected by you. Your computer can't reconnect until you tap Reconnect"
    LinkState.ServiceStopped -> "Turn Conduit on so your computer can connect"
}
