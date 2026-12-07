package com.conduit.companion.ui

import android.view.TextureView
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.conduit.companion.R

/** What [QrPairScreen] reads from and calls on [com.conduit.companion.QrPairActivity]. */
interface QrPairUi {
    val statusMessage: String
    val cameraGranted: Boolean
    val showTorch: Boolean
    val torchOn: Boolean
    val submitting: Boolean
    val pairedName: String?
    val pairedSas: String?
    var manualUri: String
    /** A pairing is stored and a scanned code would replace it: ask first (F-01). */
    val confirmReplace: Boolean
    /** The last code failed and is not retried from the camera until "Try again" (R-70). */
    val canRetry: Boolean
    fun requestCamera()
    fun submitManual()
    fun toggleTorchClicked()
    fun done()
    fun retryScan()
    fun confirmReplacePairing()
    fun cancelReplacePairing()
}

@Composable
fun QrPairScreen(ui: QrPairUi, textureView: TextureView) {
    val p = LocalPixelPalette.current
    Column(
        Modifier
            .fillMaxSize()
            .background(p.surface)
            .verticalScroll(rememberScrollState())
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Box(
                Modifier
                    .size(44.dp)
                    .pixelClickable(pressedScale = 0.92f, onClick = ui::done)
                    .clip(CircleShape)
                    .background(p.surfaceContainerHigh),
                contentAlignment = Alignment.Center,
            ) {
                PixelIcon("close", tint = p.onSurface, size = 20.dp)
            }
            Column {
                PixelText("Pair with your Mac", PixelType.titleLarge, p.onSurface)
                PixelText("Encrypted Wi-Fi · Protocol v3 PFS", PixelType.labelMedium, p.onSurfaceVariant)
            }
        }

        AnimatedContent(
            targetState = ui.pairedSas != null,
            transitionSpec = {
                (fadeIn(PixelMotion.defaultEffects()) + scaleIn(PixelMotion.defaultSpatial(), initialScale = 0.96f))
                    .togetherWith(fadeOut(PixelMotion.fastEffects()) + scaleOut(PixelMotion.fastEffects(), targetScale = 0.98f))
            },
            label = "qrState",
        ) { paired ->
            if (paired) {
                PairedCard(ui)
            } else {
                Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    PixelText(
                        "In Conduit on your Mac, choose Pair via QR and point this camera at the code. Both devices need the same Wi-Fi, or this phone's hotspot.",
                        PixelType.bodyMedium, p.onSurfaceVariant,
                    )
                    if (ui.confirmReplace) ReplaceCard(ui)
                    ScannerCard(ui, textureView)
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        PulseDot(if (ui.submitting) p.primary else p.primaryContainer, pulsing = ui.cameraGranted || ui.submitting, size = 7.dp)
                        PixelText(ui.statusMessage, PixelType.bodySmall, p.onSurfaceVariant, modifier = Modifier.weight(1f))
                    }
                    if (ui.canRetry && !ui.submitting && !ui.confirmReplace) {
                        PixelPillButton(stringResource(R.string.qr_pair_try_again), icon = "refresh", onClick = ui::retryScan)
                    }
                    ManualEntry(ui)
                }
            }
        }
    }
}

@Composable
private fun ScannerCard(ui: QrPairUi, textureView: TextureView) {
    val p = LocalPixelPalette.current
    Box(
        Modifier
            .fillMaxWidth()
            .height(340.dp)
            .clip(RoundedCornerShape(28.dp))
            .background(Color(0xFF0B0B0D)),
        contentAlignment = Alignment.Center,
    ) {
        if (ui.cameraGranted) {
            AndroidView(factory = { textureView }, modifier = Modifier.fillMaxSize())
            ScanFrame(p.primaryContainer)
            AnimatedVisibility(
                visible = ui.showTorch,
                modifier = Modifier.align(Alignment.BottomEnd).padding(14.dp),
                enter = scaleIn(PixelMotion.fastSpatial(), initialScale = 0.4f) + fadeIn(PixelMotion.fastEffects()),
                exit = scaleOut(PixelMotion.fastSpatial(), targetScale = 0.4f) + fadeOut(PixelMotion.fastEffects()),
            ) {
                Box(
                    Modifier
                        .size(52.dp)
                        .pixelClickable(pressedScale = 0.92f, haptic = true, onClick = ui::toggleTorchClicked)
                        .clip(CircleShape)
                        .background(if (ui.torchOn) p.primaryContainer else Color.Black.copy(alpha = 0.55f)),
                    contentAlignment = Alignment.Center,
                ) {
                    PixelMorphIcon(
                        if (ui.torchOn) "flashlight_on" else "flashlight_off",
                        filled = ui.torchOn,
                        tint = if (ui.torchOn) p.onPrimaryContainer else Color.White,
                        size = 24.dp,
                    )
                }
            }
        } else {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Box(Modifier.size(64.dp).clip(CircleShape).background(p.surfaceContainerHigh), contentAlignment = Alignment.Center) {
                    PixelIcon("photo_camera", tint = p.primaryContainer, size = 28.dp)
                }
                PixelText("Camera access is needed to scan", PixelType.labelLarge, Color.White)
                PixelPillButton("Allow camera", icon = "photo_camera", role = PillRole.Primary, onClick = ui::requestCamera)
            }
        }
    }
}

/** Corner brackets that breathe gently while scanning (time-based, so smooth at any refresh rate). */
@Composable
private fun ScanFrame(color: Color) {
    val reduce = reduceMotion()
    val t = rememberInfiniteTransition(label = "scan")
    val breathe by t.animateFloat(
        0f, 1f, infiniteRepeatable(tween(1600, easing = LinearEasing), RepeatMode.Reverse), label = "breathe",
    )
    Box(
        Modifier
            .size(220.dp)
            .drawWithContent {
                val phase = if (reduce) 0.5f else breathe
                val inset = 6.dp.toPx() * phase
                val arm = 38.dp.toPx()
                val r = 18.dp.toPx()
                // One top-left bracket, drawn four times rotated about the (square) frame's center.
                val corner = Path().apply {
                    moveTo(inset, inset + arm)
                    lineTo(inset, inset + r)
                    arcTo(Rect(inset, inset, inset + 2 * r, inset + 2 * r), 180f, 90f, false)
                    lineTo(inset + arm, inset)
                }
                val stroke = Stroke(width = 4.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
                val c = color.copy(alpha = 0.7f + 0.3f * phase)
                for (i in 0 until 4) {
                    rotate(90f * i) { drawPath(corner, c, style = stroke) }
                }
            },
    )
}

/** F-01: shown instead of pairing straight away when this phone already has a pairing. */
@Composable
private fun ReplaceCard(ui: QrPairUi) {
    val p = LocalPixelPalette.current
    PixelCard(padding = PaddingValues(18.dp)) {
        PixelText(stringResource(R.string.qr_pair_replace_title), PixelType.titleMedium, p.onSurface)
        Spacer(Modifier.height(6.dp))
        PixelText(stringResource(R.string.qr_pair_replace_text), PixelType.bodyMedium, p.onSurfaceVariant)
        Spacer(Modifier.height(14.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            PixelPillButton(
                stringResource(R.string.qr_pair_replace_cancel),
                modifier = Modifier.weight(1f),
                fillWidth = true,
                onClick = ui::cancelReplacePairing,
            )
            PixelPillButton(
                stringResource(R.string.qr_pair_replace_confirm),
                modifier = Modifier.weight(1f),
                role = PillRole.Destructive,
                fillWidth = true,
                onClick = ui::confirmReplacePairing,
            )
        }
    }
}

@Composable
private fun ManualEntry(ui: QrPairUi) {
    val p = LocalPixelPalette.current
    PixelCard(padding = PaddingValues(18.dp)) {
        PixelText("Or paste the pairing code", PixelType.labelLarge, p.onSurface)
        Spacer(Modifier.height(10.dp))
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(
                Modifier
                    .weight(1f)
                    .height(46.dp)
                    .clip(CircleShape)
                    .background(p.surfaceContainerLow)
                    .padding(horizontal = 16.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (ui.manualUri.isEmpty()) {
                    PixelText("conduit://pair?…", PixelType.bodyMedium, p.outline)
                }
                BasicTextField(
                    value = ui.manualUri,
                    onValueChange = { ui.manualUri = it },
                    singleLine = true,
                    enabled = !ui.submitting && !ui.confirmReplace,
                    textStyle = PixelType.bodyMedium.copy(color = p.onSurface),
                    cursorBrush = SolidColor(p.primary),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go, autoCorrectEnabled = false),
                    keyboardActions = KeyboardActions(onGo = { ui.submitManual() }),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            PixelPillButton(
                "Pair",
                role = PillRole.Primary,
                height = 46.dp,
                enabled = !ui.submitting && !ui.confirmReplace && ui.manualUri.isNotBlank(),
                onClick = ui::submitManual,
            )
        }
    }
}

@Composable
private fun PairedCard(ui: QrPairUi) {
    val p = LocalPixelPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
        PixelCard(radius = 28.dp, padding = PaddingValues(22.dp)) {
            Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.size(64.dp).clip(CircleShape).background(p.primaryContainer), contentAlignment = Alignment.Center) {
                    PixelIcon("check", tint = p.onPrimaryContainer, size = 32.dp, weight = 700)
                }
                PixelText("Paired with ${ui.pairedName ?: "your Mac"}", PixelType.titleLarge, p.onSurface, maxLines = 2)
                PixelText("Confirm this security code matches your Mac", PixelType.labelMedium, p.onSurfaceVariant)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    (ui.pairedSas ?: "").forEachIndexed { i, ch ->
                        if (i == 3) Spacer(Modifier.width(8.dp))
                        Box(
                            Modifier
                                .size(40.dp, 54.dp)
                                .clip(RoundedCornerShape(14.dp))
                                .background(p.primaryContainer),
                            contentAlignment = Alignment.Center,
                        ) {
                            PixelText(ch.toString(), PixelType.numeric(26, 700), p.onPrimaryContainer)
                        }
                    }
                }
                PixelText("Encrypted Wi-Fi is now on. Your Mac connects automatically.", PixelType.bodySmall, p.onSurfaceVariant)
            }
        }
        PixelPillButton("Done", icon = "check", role = PillRole.Primary, height = 48.dp, fillWidth = true, onClick = ui::done)
    }
}
