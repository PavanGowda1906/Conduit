package com.conduit.companion.ui

import android.os.Build
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.conduit.companion.PhoneSetup
import com.conduit.companion.R

/**
 * Setup: every permission Conduit uses, read live from Android, with the exact steps for
 * Android 16 / OriginOS 6 (including Restricted settings) and the USB alternative. Nothing here
 * is shown as allowed unless Android reports it allowed.
 */
@Composable
fun AccessScreen(status: CompanionStatus, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    ScreenHeader(
        "Setup",
        if (status.attentionCount == 0) "Everything Conduit needs is allowed." else "What Conduit can do on this phone, as Android reports it.",
    ) { ProgressRing(status.readyCount, status.access.size) }

    // First of all what saves the user every step below it.
    val computerHelps = status.attentionCount > 0
    if (computerHelps) UsbSetupCard(status, actions)

    val required = status.access.filter { it.required }
    val optional = status.access.filter { !it.required }
    AccessGroup("Required", required, actions)
    AccessGroup("Optional", optional, actions)

    if (status.showRestrictedHelp(Build.VERSION.SDK_INT)) {
        RestrictedSettingsCard(status, actions)
    }

    val saver = status.saver.takeUnless { status.saverDone }
    if (saver != null || !status.granted(AccessId.Battery)) {
        PixelCard(color = p.surfaceContainer, padding = PaddingValues(18.dp)) {
            Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                PixelIcon("battery_saver", tint = p.primary, size = 20.dp)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    PixelText("Keep Conduit running", PixelType.labelLarge, p.onSurface)
                    if (saver != null) PixelText(stringResource(R.string.makers_saver_hint), PixelType.bodySmall, p.onSurfaceVariant)
                    Steps(*keepRunningSteps(status).toTypedArray())
                    if (saver != null) {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            PixelPillButton("Open it", icon = "open_in_new", role = PillRole.Primary, height = 40.dp, onClick = actions::openMakersSaver)
                            PixelPillButton("Done", role = PillRole.Surface, height = 40.dp, onClick = actions::makersSaverDone)
                        }
                    }
                }
            }
        }
    }

    if (!computerHelps) UsbSetupCard(status, actions)
}

/** "3/6" inside a ring that fills on the default spatial spring. */
@Composable
private fun ProgressRing(ready: Int, total: Int) {
    val p = LocalPixelPalette.current
    val fraction = animateFloatAsState(if (total == 0) 1f else ready / total.toFloat(), PixelMotion.defaultSpatial(), label = "ring")
    val track = p.surfaceContainerHighest
    val fill = p.primary
    Box(
        Modifier.size(52.dp).drawBehind {
            val w = 4.dp.toPx()
            val s = Size(size.width - w, size.height - w)
            val o = Offset(w / 2, w / 2)
            drawArc(track, 0f, 360f, false, o, s, style = Stroke(w))
            drawArc(fill, -90f, 360f * fraction.value.coerceIn(0f, 1f), false, o, s, style = Stroke(w, cap = StrokeCap.Round))
        },
        contentAlignment = Alignment.Center,
    ) {
        PixelText("$ready/$total", PixelType.numeric(12, 600), p.onSurface)
    }
}

@Composable
private fun AccessGroup(title: String, items: List<AccessItem>, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionLabel(title)
        PixelSegmentedGroup {
            items.forEachIndexed { i, item ->
                var open by rememberSaveable(item.id) { mutableStateOf(false) }
                val steps = accessSteps(item.id)
                Column(Modifier.fillMaxWidth()) {
                    PixelGroupRow(
                        SegmentPosition.of(i, items.size),
                        // A missing item expands its steps; a granted one opens the system page to review it.
                        onClick = { if (item.granted || steps.isEmpty()) actions.openAccess(item.id) else open = !open },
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
                            AnimatedVisibility(
                                visible = open && !item.granted,
                                enter = fadeIn(PixelMotion.defaultEffects()) + expandVertically(PixelMotion.defaultSpatial()),
                                exit = fadeOut(PixelMotion.fastEffects()) + shrinkVertically(PixelMotion.defaultSpatial()),
                            ) {
                                Column(Modifier.padding(top = 10.dp)) { Steps(*steps.toTypedArray()) }
                            }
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
}

/** What keeps Conduit from being closed, as far as it is still to be done. */
internal fun keepRunningSteps(status: CompanionStatus): List<String> = listOfNotNull(
    "Tap Open next to Unrestricted battery and choose Allow (or Don't optimize).".takeUnless { status.granted(AccessId.Battery) },
    status.saver?.way?.takeUnless { status.saverDone },
    "If your phone lets you lock apps in Recents, lock Conduit there: clearing them then leaves it running.",
)

/** The steps shown under a missing item. */
internal fun accessSteps(id: AccessId, sdkInt: Int = Build.VERSION.SDK_INT): List<String> = when (id) {
    AccessId.Notifications -> listOf(
        "Tap Open, then switch on “Conduit notification relay” and confirm Allow.",
        "If Android says “Restricted setting”, tap OK and follow “Blocked by Restricted settings?” below.",
    )
    AccessId.Files -> listOf(
        if (sdkInt >= Build.VERSION_CODES.R) "Tap Allow, then switch on “Allow access to manage all files”."
        else "Tap Allow and choose Allow for photos, media and files.",
    )
    AccessId.Post -> listOf(
        "Tap Allow and choose Allow. If no dialog appears, turn on Notifications in App info.",
    )
    AccessId.Battery -> listOf(
        "Tap Open, find Conduit and choose Allow (Don't optimize).",
    )
    AccessId.Camera -> listOf(
        "Tap Allow and choose “While using the app”.",
    )
    AccessId.Input -> listOf(
        "Tap Settings › Installed apps (or Downloaded apps) › Conduit Input › switch it on.",
        "If the switch is greyed out, follow “Blocked by Restricted settings?” below.",
    )
    AccessId.Nearby -> listOf(
        "Tap Allow and choose Allow for “Nearby devices”.",
        "If no dialog appears, turn on Nearby devices under Permissions in App info.",
    )
}

/** Numbered steps. */
@Composable
private fun Steps(vararg steps: String) {
    val p = LocalPixelPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        steps.forEachIndexed { i, step ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.size(18.dp).drawBehind { drawCircle(p.primaryContainer) }, contentAlignment = Alignment.Center) {
                    PixelText("${i + 1}", PixelType.numeric(10, 700), p.onPrimaryContainer)
                }
                PixelText(step, PixelType.bodySmall, p.onSurfaceVariant, Modifier.weight(1f))
            }
        }
    }
}

/** Android 13+ blocks Notification access and Accessibility for apps installed from a browser or file manager. */
@Composable
private fun RestrictedSettingsCard(status: CompanionStatus, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    PixelCard(color = p.surfaceContainer, padding = PaddingValues(18.dp)) {
        Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            PixelIcon("lock", tint = p.primary, size = 20.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                PixelText("Blocked by Restricted settings?", PixelType.labelLarge, p.onSurface)
                PixelText(restrictedSummary(status), PixelType.bodySmall, p.onSurfaceVariant)
                Steps(
                    "Tap Open next to Notification access once. When Android shows “Restricted setting”, tap OK.",
                    "Tap App info below, then ⋮ (top right) › “Allow restricted settings”, and confirm with your PIN or fingerprint.",
                    "Come back here and tap Open again: the switch now works. Do the same for Conduit Input if you want remote touch.",
                    "App info is also at Settings › Apps › Conduit. The ⋮ option only appears after step 1.",
                )
                PixelPillButton("App info", icon = "open_in_new", role = PillRole.Primary, height = 40.dp, onClick = actions::openAppInfo)
                PixelText(stringResource(R.string.notif_restricted_hint), PixelType.labelSmall, p.onSurfaceVariant)
            }
        }
    }
}

internal fun restrictedSummary(status: CompanionStatus): String {
    val how = when (status.installSource) {
        PhoneSetup.InstallSource.Usb -> "Installed over USB (adb)."
        PhoneSetup.InstallSource.Store -> "Installed from an app store."
        PhoneSetup.InstallSource.Sideloaded -> "Installed by ${status.installer ?: "another app"}, so Android may restrict it."
        PhoneSetup.InstallSource.Unknown -> "Android didn't say how Conduit was installed."
    }
    val state = when (status.restricted) {
        PhoneSetup.RestrictedState.Allowed -> "Android reports restricted settings as allowed for Conduit."
        PhoneSetup.RestrictedState.Blocked -> "Android reports restricted settings as blocked for Conduit."
        PhoneSetup.RestrictedState.Unknown -> "Android doesn't report whether restricted settings are blocked."
    }
    return "$how $state"
}

/**
 * The USB route: Conduit on the computer grants what Android allows granting over adb, by itself for a new
 * phone and with one click later. The same commands can be copied, for a computer without Conduit's help.
 */
@Composable
private fun UsbSetupCard(status: CompanionStatus, actions: CompanionActions) {
    val p = LocalPixelPalette.current
    val feedback = LocalFeedback.current
    var showCommands by rememberSaveable { mutableStateOf(false) }
    PixelCard(color = p.surfaceContainer, padding = PaddingValues(18.dp)) {
        Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            PixelIcon("usb", tint = p.primary, size = 20.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                PixelText("Let your computer do this", PixelType.labelLarge, p.onSurface)
                PixelText(
                    if (status.paired) {
                        "Plug this phone into your computer with USB debugging on. In Conduit there, open Settings and press Set up everything: it allows what is missing here."
                    } else {
                        "Plug this phone into your computer with USB debugging on, and open Conduit there. It pairs by itself and allows what is missing here."
                    },
                    PixelType.bodySmall, p.onSurfaceVariant,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    PixelPillButton(if (showCommands) "Hide commands" else "Show commands", icon = "key", role = PillRole.Tonal, height = 36.dp) {
                        showCommands = !showCommands
                    }
                    PixelPillButton("Copy", icon = "content_copy", role = PillRole.Surface, height = 36.dp) {
                        actions.copyText("Conduit adb setup", adbScript(), sensitive = false)
                        feedback.showHint("Commands copied")
                    }
                }
                AnimatedVisibility(
                    visible = showCommands,
                    enter = fadeIn(PixelMotion.defaultEffects()) + expandVertically(PixelMotion.defaultSpatial()),
                    exit = fadeOut(PixelMotion.fastEffects()) + shrinkVertically(PixelMotion.defaultSpatial()),
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        PhoneSetup.ADB_GRANTS.forEach { g ->
                            Column {
                                PixelText(g.title + if (g.optIn) " (optional)" else "", PixelType.labelMedium, p.onSurface)
                                PixelText(g.display(), PixelType.numeric(11), p.onSurfaceVariant)
                            }
                        }
                        PixelText(
                            "Replace <serial> with this phone's USB serial from `adb devices -l`. Afterwards, check this screen: only what Android reports as allowed is shown with a tick.",
                            PixelType.labelSmall, p.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

/** Plain-text script for the clipboard; commands only, nothing about the user. */
internal fun adbScript(): String = buildString {
    appendLine("# Conduit companion: grants Android allows over USB. Replace <serial> first.")
    PhoneSetup.ADB_GRANTS.forEach { g ->
        appendLine("# ${g.title}${if (g.optIn) " (optional)" else ""}")
        appendLine(g.display())
    }
}
