package com.conduit.companion.ui

import android.os.Build
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.conduit.companion.R

@Composable
fun AccessScreen(status: CompanionStatus, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    ScreenHeader(
        "Access",
        if (status.attentionCount == 0) "Everything Conduit needs is allowed." else "What Conduit can do on this phone, as Android reports it.",
    )

    val required = status.access.filter { it.required }
    val optional = status.access.filter { !it.required }
    AccessGroup("Required", required, actions)
    AccessGroup("Optional", optional, actions)

    val notifications = status.access("notifications")
    if (!notifications.granted && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        PixelCard(color = p.surfaceContainer, padding = PaddingValues(18.dp)) {
            Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                PixelIcon("info", tint = p.primary, size = 20.dp)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    PixelText("Seeing “Restricted setting”?", PixelType.labelLarge, p.onSurface)
                    PixelText(stringResource(R.string.notif_restricted_hint), PixelType.bodySmall, p.onSurfaceVariant)
                    PixelPillButton("App info", icon = "open_in_new", role = PillRole.Surface, height = 36.dp, onClick = actions::openAppInfo)
                }
            }
        }
    }
}

@Composable
private fun AccessGroup(title: String, items: List<AccessItem>, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel(title)
        PixelSegmentedGroup {
            items.forEachIndexed { i, item ->
                PixelGroupRow(
                    SegmentPosition.of(i, items.size),
                    // The whole row opens the fix; granted rows open the system page to review it.
                    onClick = { actions.openAccess(item.id) },
                ) {
                    CircleBadge(
                        item.icon,
                        highlighted = item.granted,
                        tint = if (item.granted) p.primary else if (item.required) p.error else p.onSurfaceVariant,
                    )
                    Spacer(Modifier.width(14.dp))
                    Column(Modifier.weight(1f)) {
                        PixelText(item.title, PixelType.labelLarge, p.onSurface)
                        PixelText(item.subtitle, PixelType.bodySmall, p.onSurfaceVariant)
                    }
                    Spacer(Modifier.width(10.dp))
                    AnimatedContent(
                        targetState = item.granted,
                        transitionSpec = {
                            (scaleIn(PixelMotion.fastSpatial(), initialScale = 0.4f) + fadeIn(PixelMotion.fastEffects()))
                                .togetherWith(fadeOut(PixelMotion.fastEffects()))
                        },
                        label = "access",
                    ) { granted ->
                        if (granted) {
                            PixelIcon("check_circle", tint = p.primary, size = 24.dp, filled = true)
                        } else {
                            PixelPillButton(item.actionLabel ?: "Open", role = PillRole.Primary, height = 36.dp) {
                                actions.openAccess(item.id)
                            }
                        }
                    }
                }
            }
        }
    }
}
