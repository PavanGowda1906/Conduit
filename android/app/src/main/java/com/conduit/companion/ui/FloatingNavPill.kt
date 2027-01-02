package com.conduit.companion.ui

import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/** Companion destinations, in pill order. */
enum class Destination(val label: String, val icon: String) {
    Home("Home", "home"),
    Connect("Connect", "link"),
    Access("Setup", "shield"),
    Settings("Settings", "settings"),
}

/**
 * The floating capsule navigation bar from the Mac workspace. The active destination expands into
 * a `primaryContainer` pill with a filled icon and its label while the previous one collapses, all
 * on the default spatial spring. Widths and fills are computed in the layout and draw phases, so
 * the animation never recomposes and stays locked to the display's frame rate.
 */
@Composable
fun FloatingNavPill(
    selected: Destination,
    attentionCount: Int,
    onSelect: (Destination) -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier
            .pixelFloatingCapsule()
            .padding(6.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Destination.entries.forEach { item ->
            NavItem(
                item = item,
                active = item == selected,
                badge = if (item == Destination.Access) attentionCount else 0,
                onClick = { onSelect(item) },
            )
        }
    }
}

@Composable
private fun NavItem(item: Destination, active: Boolean, badge: Int, onClick: () -> Unit) {
    val p = LocalPixelPalette.current
    val progress = animateFloatAsState(if (active) 1f else 0f, PixelMotion.defaultSpatial(), label = "nav")
    val fg = animateColorAsState(if (active) p.onPrimaryContainer else p.onSurfaceVariant, PixelMotion.fastEffects(), label = "navFg")
    val pill = p.primaryContainer
    Box {
        Layout(
            content = {
                PixelMorphIcon(item.icon, filled = active, tint = { fg.value }, size = 22.dp)
                PixelText(
                    // Four tabs have to stay on the screen: with large text the word grows only a little.
                    item.label, PixelType.labelLarge.upTo(18.dp), { fg.value },
                    Modifier.graphicsLayer { alpha = progress.value.coerceIn(0f, 1f) },
                    maxLines = 1,
                )
            },
            modifier = Modifier
                .height(48.dp)
                .pixelSelectable(selected = active, pressedScale = 0.92f, role = Role.Tab, onClick = onClick)
                // The label and rolling badge digits become one spoken name; role and selection stay.
                .clearAndSetSemantics { contentDescription = A11yText.navItem(item.label, badge) }
                .clipToBounds()
                .drawBehind {
                    val v = progress.value.coerceIn(0f, 1f)
                    if (v > 0.001f) {
                        drawRoundRect(pill.copy(alpha = v), cornerRadius = CornerRadius(size.height / 2))
                    }
                },
        ) { measurables, constraints ->
            val v = progress.value.coerceAtLeast(0f)
            val icon = measurables[0].measure(Constraints())
            val label = measurables[1].measure(Constraints())
            val collapsedPad = 13.dp.roundToPx()
            val expandedPad = 18.dp.roundToPx()
            val gap = 8.dp.roundToPx()
            val pad = collapsedPad + ((expandedPad - collapsedPad) * v)
            val labelSpace = (gap + label.width) * v
            val width = (pad * 2 + icon.width + labelSpace).roundToInt()
            val height = constraints.maxHeight.takeIf { it != Constraints.Infinity } ?: icon.height
            layout(width, height) {
                val x = pad.roundToInt()
                icon.placeRelative(x, (height - icon.height) / 2)
                label.placeRelative(x + icon.width + gap, (height - label.height) / 2)
            }
        }
        AnimatedVisibility(
            visible = badge > 0,
            modifier = Modifier.align(Alignment.TopEnd).offset(x = 2.dp, y = (-2).dp),
            enter = scaleIn(PixelMotion.fastSpatial(), initialScale = 0.2f) + fadeIn(PixelMotion.fastEffects()),
            exit = scaleOut(PixelMotion.fastSpatial(), targetScale = 0.2f) + fadeOut(PixelMotion.fastEffects()),
        ) {
            Box(
                Modifier
                    .clearAndSetSemantics { } // spoken with the tab's name
                    .defaultMinSize(minWidth = 18.dp, minHeight = 18.dp)
                    .clip(CircleShape)
                    .background(p.primary)
                    .border(1.5.dp, p.surfaceContainerHigh, CircleShape)
                    .padding(horizontal = 5.dp),
                contentAlignment = Alignment.Center,
            ) {
                RollingNumber(badge, PixelType.numeric(10, 700), p.onPrimary)
            }
        }
    }
}

/** Compact twin of the Mac's companion status pill: connection dot + route, where the window has room for it. */
@Composable
fun CompanionStatusPill(status: CompanionStatus, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val p = LocalPixelPalette.current
    val (label, icon) = when {
        !status.paired -> "Pair" to "qr_code_scanner"
        else -> when (status.link) {
            LinkState.ConnectedUsb -> "Cable" to "usb"
            LinkState.ConnectedWifi -> "Wi-Fi" to "wifi"
            LinkState.ConnectedEthernet -> "Ethernet" to "hub"
            LinkState.Waiting -> "Waiting" to "sync"
            LinkState.Paused -> "Paused" to "pause"
            LinkState.ServiceStopped -> "Off" to "power_settings_new"
        }
    }
    val dot = when (status.link) {
        LinkState.ConnectedUsb, LinkState.ConnectedWifi, LinkState.ConnectedEthernet, LinkState.Waiting -> p.primary
        LinkState.Paused, LinkState.ServiceStopped -> p.outline
    }
    Row(
        modifier
            .height(60.dp)
            .pixelClickable(pressedScale = 0.94f, haptic = true, onClick = onClick)
            .semantics { contentDescription = statusPillLabel(status) }
            .pixelFloatingCapsule()
            .padding(start = 8.dp, end = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        PulseDot(dot, pulsing = status.paired && status.link == LinkState.Waiting, size = 8.dp)
        PixelMorphIcon(icon, filled = status.connected, tint = if (status.connected) p.primary else p.onSurfaceVariant, size = 20.dp)
        PixelText(label, PixelType.labelLarge, p.onSurface, Modifier.clearAndSetSemantics { }, maxLines = 1)
    }
}

/** The pill for a screen reader: how things stand, and what a tap does, which differs each time. */
internal fun statusPillLabel(status: CompanionStatus): String = when (heroStage(status)) {
    HeroStage.Unpaired -> "No computer paired. Opens the scanner"
    HeroStage.Off -> "Conduit is off. Turns it on"
    HeroStage.Paused, HeroStage.PausedForAWhile -> "Paused. Reconnects"
    HeroStage.Waiting -> "Waiting for your computer. Opens Connect"
    HeroStage.Connected -> "${linkLine(status)}. Opens Connect"
}

/** `surfaceContainerHigh` capsule with a 1dp `outlineVariant` stroke and a soft tonal shadow. */
@Composable
fun Modifier.pixelFloatingCapsule(): Modifier {
    val p = LocalPixelPalette.current
    val shadow = Color.Black.copy(alpha = if (p.isDark) 0.5f else 0.18f)
    return this
        .shadow(14.dp, CircleShape, ambientColor = shadow, spotColor = shadow)
        .clip(CircleShape)
        .background(p.surfaceContainerHigh)
        .border(1.dp, p.outlineVariant.copy(alpha = 0.28f), CircleShape)
}
