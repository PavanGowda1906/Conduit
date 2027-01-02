package com.conduit.companion.ui

import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.conduit.companion.CallerLookup
import com.conduit.companion.R

@Composable
fun SettingsScreen(
    status: CompanionStatus,
    theme: ResolvedTheme,
    prefs: ThemePrefs,
    actions: CompanionActions,
) {
    val p = LocalPixelPalette.current
    ScreenHeader("Settings", "Style, calls and background behavior.")

    // Wallpaper & Style
    PixelCard(radius = 28.dp, padding = PaddingValues(20.dp), modifier = Modifier.animateContentSize(PixelMotion.defaultSpatial())) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            CircleBadge("palette", highlighted = true, size = 44.dp)
            Column(Modifier.weight(1f)) {
                PixelText("Wallpaper & Style", PixelType.titleLarge, p.onSurface)
                PixelText("Match your computer, or use this phone's colors", PixelType.bodySmall, p.onSurfaceVariant)
            }
        }
        Spacer(Modifier.size(18.dp))
        SectionLabel("Theme")
        Spacer(Modifier.size(6.dp))
        PixelSegmentedButtons(
            ThemeSource.entries.map { it to it.label },
            selected = prefs.source,
            onSelect = prefs::updateSource,
        )
        Spacer(Modifier.size(10.dp))
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            PixelIcon(if (prefs.source == ThemeSource.MatchMac) "desktop_windows" else "smartphone", tint = p.primary, size = 16.dp)
            PixelText(theme.description, PixelType.bodySmall, p.onSurfaceVariant)
        }
        Spacer(Modifier.size(14.dp))
        PalettePreview(p)
        Spacer(Modifier.size(18.dp))
        SectionLabel("Appearance")
        Spacer(Modifier.size(6.dp))
        val macDecides = prefs.source == ThemeSource.MatchMac && MacThemeStore.current != null
        PixelSegmentedButtons(
            AppearanceMode.entries.map { it to it.label },
            selected = prefs.appearance,
            onSelect = prefs::updateAppearance,
            enabled = !macDecides,
        )
        if (macDecides) {
            Spacer(Modifier.size(8.dp))
            PixelText("Your computer's theme decides light or dark.", PixelType.labelSmall, p.onSurfaceVariant)
        }
    }

    // Calls
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel("Calls")
        PixelSegmentedGroup {
            PixelToggleRow(
                SegmentPosition.First, "phone_in_talk", Names.CALLS,
                when {
                    !status.hasTelephony -> stringResource(R.string.call_unsupported)
                    status.callAwareness -> "On. Your computer shows calls, and can answer or end them."
                    else -> stringResource(R.string.call_off)
                },
                checked = status.callAwareness,
                onCheckedChange = actions::setCallAwareness,
                enabled = status.hasTelephony,
            )
            if (status.callAwareness && status.callerLookup != CallerLookup.NotNeeded) {
                PixelToggleRow(
                    SegmentPosition.Middle, "call", Names.CALLER, callerLine(status),
                    checked = status.callerLookup != CallerLookup.Off,
                    onCheckedChange = actions::setCallerLookup,
                )
            }
            PixelGroupRow(SegmentPosition.Last) {
                PixelText(stringResource(R.string.call_description), PixelType.bodySmall, p.onSurfaceVariant)
            }
        }
    }

    // Clipboard
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel("Clipboard")
        PixelSegmentedGroup {
            PixelToggleRow(
                SegmentPosition.Single, "content_paste", "Say when something arrives",
                stringResource(R.string.clipboard_notice_description),
                checked = status.clipNotice,
                onCheckedChange = actions::setClipNotice,
            )
        }
    }

    // Wireless camera & screen
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel("Camera & screen")
        PixelSegmentedGroup {
            PixelGroupRow(SegmentPosition.First) {
                CircleBadge("screen_share", highlighted = true)
                Spacer(Modifier.width(14.dp))
                Column(Modifier.weight(1f)) {
                    PixelText("Without a cable", PixelType.labelLarge, p.onSurface)
                    PixelText(stringResource(R.string.wireless_media_description), PixelType.bodySmall, p.onSurfaceVariant)
                }
            }
            PixelNavRow(
                SegmentPosition.Last, "touch_app",
                Names.CONTROL_FROM + if (status.granted(AccessId.Input)) " · On" else " · Off",
                stringResource(R.string.wireless_media_input_disclosure),
                highlighted = status.granted(AccessId.Input),
            ) { actions.openAccess(AccessId.Input) }
        }
    }

    // Battery
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel("Background")
        PixelCard(padding = PaddingValues(18.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                CircleBadge("battery_saver", highlighted = status.granted(AccessId.Battery))
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    PixelText("Battery & autostart", PixelType.labelLarge, p.onSurface)
                    PixelText(status.saver?.way ?: stringResource(R.string.battery_autostart_hint), PixelType.bodySmall, p.onSurfaceVariant)
                    ButtonFlow {
                        PixelPillButton("Battery settings", role = PillRole.Tonal, onClick = actions::openBatterySettings)
                        if (status.saver != null) {
                            PixelPillButton("Phone's own saver", role = PillRole.Tonal, onClick = actions::openMakersSaver)
                        }
                        PixelPillButton("App info", role = PillRole.Surface, onClick = actions::openAppInfo)
                    }
                }
            }
        }
    }

    // About
    val context = LocalContext.current
    val version = remember(context) {
        runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull() ?: "?"
    }
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel("About")
        val rows = listOf(
            "Conduit companion" to "Version $version",
            "Privacy" to "Links only to your paired computer, by cable or encrypted Wi-Fi. Nothing leaves your devices.",
        )
        PixelSegmentedGroup {
            rows.forEachIndexed { i, (title, value) ->
                PixelGroupRow(SegmentPosition.of(i, rows.size)) {
                    Column(Modifier.weight(1f)) {
                        PixelText(title, PixelType.labelLarge, p.onSurface)
                        PixelText(value, PixelType.bodySmall, p.onSurfaceVariant)
                    }
                }
            }
        }
    }
}

@Composable
private fun PalettePreview(p: PixelPalette) {
    val swatches = listOf(p.surface, p.surfaceContainerHigh, p.secondaryContainer, p.primaryContainer, p.primary, p.errorContainer)
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        swatches.forEach { c ->
            Box(
                Modifier
                    .size(28.dp)
                    .clip(CircleShape)
                    .background(c)
                    .border(1.dp, p.outlineVariant, CircleShape),
            )
        }
    }
}

@Composable
private fun callerLine(status: CompanionStatus): String = stringResource(
    when {
        // It goes out with this phone's alerts.
        !status.granted(AccessId.Notifications) -> R.string.caller_needs_alerts
        status.callerLookup == CallerLookup.On -> R.string.caller_on
        status.callerLookup == CallerLookup.NumberOnly -> R.string.caller_number_only
        status.callerIsKept -> R.string.caller_kept
        else -> R.string.caller_off
    },
)
