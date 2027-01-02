package com.conduit.companion.ui

import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.disabled
import androidx.compose.foundation.selection.toggleable
import android.view.HapticFeedbackConstants
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutLinearInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorProducer
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import kotlin.math.roundToInt

// Performance rule for everything below: animated values are read inside draw / layout /
// graphicsLayer lambdas, never in composition, so a running spring costs one draw per frame
// instead of a recomposition per frame.

// MARK: - Press feedback

/**
 * Press compression (fast effects) with a springy rebound (fast spatial) and an optional haptic
 * tick: the Android twin of the Mac's `PixelTactileButtonStyle`.
 */
@Composable
fun Modifier.pixelClickable(
    enabled: Boolean = true,
    pressedScale: Float = 0.97f,
    haptic: Boolean = false,
    role: Role = Role.Button,
    onClick: () -> Unit,
): Modifier {
    val view = LocalView.current
    // R-73: the press is followed and drawn by the PressScale indication node, not read here.
    return this.clickable(interactionSource = null, indication = PressScale(pressedScale), enabled = enabled, role = role) {
        if (haptic) view.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
        onClick()
    }
}

/**
 * [pixelClickable] for an on/off control: reports a switch with its value, and "disabled" when
 * [enabled] is false (the tap still reaches [onToggle], which shows the hint). R-72.
 */
@Composable
fun Modifier.pixelToggleable(
    value: Boolean,
    enabled: Boolean,
    pressedScale: Float,
    haptic: Boolean = false,
    onToggle: () -> Unit,
): Modifier {
    val view = LocalView.current
    return this
        .toggleable(value = value, interactionSource = null, indication = PressScale(pressedScale), role = Role.Switch) {
            if (haptic) view.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
            onToggle()
        }
        .semantics { if (!enabled) disabled() }
}

/** [pixelClickable] for an item that is one of a set (nav tabs): it reports its selection (R-72). */
@Composable
fun Modifier.pixelSelectable(selected: Boolean, pressedScale: Float, role: Role, onClick: () -> Unit): Modifier {
    val view = LocalView.current
    return this.selectable(selected = selected, interactionSource = null, indication = PressScale(pressedScale), role = role) {
        view.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
        onClick()
    }
}

@Composable
fun PixelText(
    text: String,
    style: TextStyle,
    color: Color,
    modifier: Modifier = Modifier,
    maxLines: Int = Int.MAX_VALUE,
) {
    BasicText(text = text, modifier = modifier, style = style, color = { color }, maxLines = maxLines, overflow = TextOverflow.Ellipsis)
}

/** Text whose color is read at draw time (for animated colors). */
@Composable
fun PixelText(
    text: String,
    style: TextStyle,
    color: ColorProducer,
    modifier: Modifier = Modifier,
    maxLines: Int = Int.MAX_VALUE,
) {
    BasicText(text = text, modifier = modifier, style = style, color = color, maxLines = maxLines, overflow = TextOverflow.Ellipsis)
}

@Composable
private fun animatedColor(target: Color, fast: Boolean = false) =
    animateColorAsState(target, if (fast) PixelMotion.fastEffects() else PixelMotion.defaultEffects(), label = "color")

// MARK: - Cards & grouped rows

@Composable
fun PixelCard(
    modifier: Modifier = Modifier,
    radius: Dp = 24.dp,
    color: Color = LocalPixelPalette.current.surfaceContainerHigh,
    padding: PaddingValues = PaddingValues(20.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(radius))
            .background(color)
            .padding(padding),
        content = content,
    )
}

enum class SegmentPosition {
    Single, First, Middle, Last;

    companion object {
        fun of(index: Int, count: Int) = when {
            count <= 1 -> Single
            index == 0 -> First
            index >= count - 1 -> Last
            else -> Middle
        }
    }
}

/** Android 16 grouped stack: 24dp outer corners, 6dp inner corners, 2dp gaps. */
@Composable
fun PixelSegmentedGroup(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(2.dp), content = content)
}

private fun groupShape(position: SegmentPosition): RoundedCornerShape {
    val outer = 24.dp
    val inner = 6.dp
    val top = if (position == SegmentPosition.Single || position == SegmentPosition.First) outer else inner
    val bottom = if (position == SegmentPosition.Single || position == SegmentPosition.Last) outer else inner
    return RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom)
}

/** One row of a grouped stack. With [onClick] the whole row is the touch target. */
@Composable
fun PixelGroupRow(
    position: SegmentPosition,
    modifier: Modifier = Modifier,
    color: Color = LocalPixelPalette.current.surfaceContainerHigh,
    padding: PaddingValues = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
    onClick: (() -> Unit)? = null,
    content: @Composable RowScope.() -> Unit,
) {
    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = 64.dp)
            .then(if (onClick != null) Modifier.pixelClickable(pressedScale = 0.985f, onClick = onClick) else Modifier)
            .clip(groupShape(position))
            .background(color)
            .padding(padding),
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
}

/** Icon + title + subtitle row with a trailing switch; tapping anywhere on the row toggles it. */
@Composable
fun PixelToggleRow(
    position: SegmentPosition,
    icon: String,
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    enabled: Boolean = true,
    onDisabledClick: (() -> Unit)? = null,
) {
    val p = LocalPixelPalette.current
    val view = LocalView.current
    val interaction = remember { MutableInteractionSource() }
    // R-72: a switch with an on/off value (and "disabled") for accessibility, not a plain button.
    // A disabled row still answers a tap with its hint.
    val toggle = Modifier
        .toggleable(
            value = checked,
            interactionSource = interaction,
            indication = PressScale(0.985f),
            role = Role.Switch,
        ) {
            if (enabled) {
                view.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
                onCheckedChange(it)
            } else {
                onDisabledClick?.invoke()
            }
        }
        .semantics { if (!enabled) disabled() }
    PixelGroupRow(position, modifier = toggle) {
        CircleBadge(icon, highlighted = checked)
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            PixelText(title, PixelType.labelLarge, p.onSurface)
            PixelText(subtitle, PixelType.bodySmall, p.onSurfaceVariant)
        }
        Spacer(Modifier.width(12.dp))
        PixelSwitch(checked, enabled = enabled, interaction = interaction)
    }
}

/** Icon + title + subtitle row that opens something (chevron affordance). */
@Composable
fun PixelNavRow(position: SegmentPosition, icon: String, title: String, subtitle: String, highlighted: Boolean = false, onClick: () -> Unit) {
    val p = LocalPixelPalette.current
    PixelGroupRow(position, onClick = onClick) {
        CircleBadge(icon, highlighted = highlighted)
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            PixelText(title, PixelType.labelLarge, p.onSurface)
            PixelText(subtitle, PixelType.bodySmall, p.onSurfaceVariant)
        }
        Spacer(Modifier.width(8.dp))
        PixelIcon("chevron_right", tint = p.onSurfaceVariant)
    }
}

@Composable
fun CircleBadge(icon: String, highlighted: Boolean, size: Dp = 40.dp, tint: Color? = null, container: Color? = null) {
    val p = LocalPixelPalette.current
    val bg = container ?: p.surfaceContainerLow
    Box(
        Modifier
            .size(size)
            .drawBehind { drawCircle(bg) },
        contentAlignment = Alignment.Center,
    ) {
        PixelMorphIcon(icon, filled = highlighted, tint = tint ?: if (highlighted) p.primary else p.onSurfaceVariant, size = size * 0.5f)
    }
}

// MARK: - Quick Settings tile

/**
 * Android 16 Quick Settings toggle tile, the twin of the Mac's `PixelQuickTile`: 0.96 press,
 * 28dp stadium (off) ↔ 20dp squircle (on) corner morph on fast spatial, outlined ↔ filled icon,
 * default-effects fill. [state] ("On" / "Off" / "Waiting") is always spelled out so a tile reads
 * as a toggle at a glance. A disabled tile still answers taps through [onDisabledClick].
 */
@Composable
fun PixelQuickTile(
    title: String,
    state: String,
    icon: String,
    active: Boolean,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onDisabledClick: (() -> Unit)? = null,
    onClick: () -> Unit,
) {
    val p = LocalPixelPalette.current
    val corner = animateDpAsState(if (active) 20.dp else 28.dp, PixelMotion.fastSpatial(), label = "corner")
    val fill = animatedColor(if (active) p.primaryContainer else p.surfaceContainerHigh)
    val badge = animatedColor(if (active) p.onPrimaryContainer.copy(alpha = 0.14f) else p.surfaceContainerLow)
    val fg = animatedColor(if (active) p.onPrimaryContainer else p.onSurface)
    val fgVariant = animatedColor(if (active) p.onPrimaryContainer.copy(alpha = 0.8f) else p.onSurfaceVariant)
    Row(
        modifier
            .heightIn(min = 76.dp)
            // R-72: a quick tile is an on/off switch for accessibility; disabled ones still hint.
            .pixelToggleable(active, enabled, pressedScale = 0.96f, haptic = enabled) { if (enabled) onClick() else onDisabledClick?.invoke() }
            .graphicsLayer { alpha = if (enabled) 1f else 0.5f }
            .drawBehind { drawRoundRect(fill.value, cornerRadius = CornerRadius(corner.value.toPx())) }
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(40.dp).drawBehind { drawCircle(badge.value) }, contentAlignment = Alignment.Center) {
            PixelMorphIcon(icon, filled = active, tint = if (active) p.onPrimaryContainer else p.onSurfaceVariant)
        }
        Column(Modifier.weight(1f)) {
            PixelText(title, PixelType.labelLarge, { fg.value })
            PixelText(state, PixelType.labelSmall, { fgVariant.value })
        }
    }
}

// MARK: - Switch

/**
 * M3 Expressive switch: 52×32 track, thumb grows 20→24dp when on and stretches to 28dp while
 * the owning row ([interaction]) is pressed. Drawing only: the row is the toggleable control.
 */
@Composable
fun PixelSwitch(checked: Boolean, enabled: Boolean = true, interaction: InteractionSource? = null) {
    val p = LocalPixelPalette.current
    val pressed = interaction?.collectIsPressedAsState()?.value == true
    val thumbW = animateDpAsState(if (pressed) 28.dp else if (checked) 24.dp else 20.dp, PixelMotion.fastSpatial(), label = "tw")
    val thumbH = animateDpAsState(if (checked) 24.dp else 20.dp, PixelMotion.fastSpatial(), label = "th")
    val travel = animateFloatAsState(if (checked) 1f else 0f, PixelMotion.fastSpatial(), label = "travel")
    val track = animatedColor(if (checked) p.primaryContainer else p.surfaceContainerHighest)
    val border = animatedColor(if (checked) p.primaryContainer else p.outline)
    val thumb = animatedColor(if (checked) p.onPrimaryContainer else p.outline)
    val glyph = animatedColor(if (checked) p.primaryContainer else p.surfaceContainerHighest)
    Box(
        Modifier
            .size(52.dp, 32.dp)
            .graphicsLayer { alpha = if (enabled) 1f else 0.45f }
            .drawBehind {
                val r = CornerRadius(size.height / 2)
                drawRoundRect(border.value, cornerRadius = r)
                val inset = 2.dp.toPx()
                drawRoundRect(
                    track.value,
                    topLeft = Offset(inset, inset),
                    size = Size(size.width - 2 * inset, size.height - 2 * inset),
                    cornerRadius = CornerRadius(size.height / 2 - inset),
                )
            },
        contentAlignment = Alignment.CenterStart,
    ) {
        Box(
            Modifier
                .layout { measurable, _ ->
                    // Size and position come from the springs at layout time (no recomposition).
                    val w = thumbW.value.roundToPx()
                    val h = thumbH.value.roundToPx()
                    val placeable = measurable.measure(Constraints.fixed(w, h))
                    layout(w, h) { placeable.place(0, 0) }
                }
                .offset {
                    val start = 6.dp.toPx()
                    val end = 4.dp.toPx()
                    val span = 52.dp.toPx() - start - end - thumbW.value.toPx()
                    IntOffset((start + span * travel.value).roundToInt(), 0)
                }
                // A stadium: a circle at rest, stretched while pressed.
                .drawBehind { drawRoundRect(thumb.value, cornerRadius = CornerRadius(size.height / 2)) },
            contentAlignment = Alignment.Center,
        ) {
            PixelIcon(if (checked) "check" else "close", tint = { glyph.value }, size = 14.dp, weight = 700)
        }
    }
}

// MARK: - Pill buttons

enum class PillRole { Primary, Tonal, Surface, Destructive }

@Composable
fun PixelPillButton(
    text: String,
    modifier: Modifier = Modifier,
    icon: String? = null,
    role: PillRole = PillRole.Tonal,
    height: Dp = 48.dp,
    enabled: Boolean = true,
    fillWidth: Boolean = false,
    onClick: () -> Unit,
) {
    val p = LocalPixelPalette.current
    val bg = animatedColor(
        when (role) {
            PillRole.Primary -> p.strong
            PillRole.Tonal -> p.surfaceContainerHighest
            PillRole.Surface -> p.surfaceContainerLow
            PillRole.Destructive -> p.errorContainer
        },
    )
    val fg = when (role) {
        PillRole.Primary -> p.onStrong
        PillRole.Tonal, PillRole.Surface -> p.onSurface
        PillRole.Destructive -> p.onErrorContainer
    }
    Row(
        modifier
            .then(if (fillWidth) Modifier.fillMaxWidth() else Modifier)
            .heightIn(min = height)
            .pixelClickable(enabled = enabled, haptic = role == PillRole.Primary, onClick = onClick)
            .graphicsLayer { alpha = if (enabled) 1f else 0.45f }
            .drawBehind { drawRoundRect(bg.value, cornerRadius = CornerRadius(minOf(size.height / 2, 28.dp.toPx()))) }
            .padding(horizontal = 18.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
    ) {
        if (icon != null) PixelIcon(icon, tint = fg, size = 18.dp, filled = role == PillRole.Primary)
        PixelText(text, PixelType.labelLarge.copy(textAlign = TextAlign.Center), fg, Modifier.weight(1f, fill = false))
    }
}

/** Round icon-only button (overflow menus, close). */
@Composable
fun PixelIconButton(icon: String, contentDescription: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val p = LocalPixelPalette.current
    Box(
        modifier
            .size(48.dp)
            .pixelClickable(pressedScale = 0.9f, onClick = onClick)
            .drawBehind { drawCircle(p.surfaceContainerHighest) }
            .semantics { this.contentDescription = contentDescription },
        contentAlignment = Alignment.Center,
    ) {
        PixelIcon(icon, tint = p.onSurface, size = 20.dp)
    }
}

// MARK: - Connected segmented buttons

/** Where the highlight of segment [index] starts, from the left; right-to-left languages count from the right. */
internal fun segmentLeft(index: Float, segment: Float, gap: Float, width: Float, direction: LayoutDirection): Float {
    val start = (segment + gap) * index
    return if (direction == LayoutDirection.Rtl) width - segment - start else start
}

/**
 * Equal-width segments with a gliding selected pill (fast spatial, layout-phase offset) and an
 * inline checkmark, the twin of the Mac's `PixelSegmentedButtons`.
 */
@Composable
fun <T> PixelSegmentedButtons(
    options: List<Pair<T, String>>,
    selected: T,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    track: Color = LocalPixelPalette.current.surfaceContainerLow,
) {
    if (options.size > 2 && veryTight) {
        Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
            options.chunked(if (options.size == 3) 1 else 2).forEach { PixelSegmentedButtons(it, selected, onSelect, enabled = enabled, track = track) }
        }
        return
    }
    val p = LocalPixelPalette.current
    val view = LocalView.current
    // -1: the chosen one is in another row.
    val index = options.indexOfFirst { it.first == selected }
    val glide = animateFloatAsState(index.toFloat(), PixelMotion.fastSpatial(), label = "glide")
    val gap = 4.dp
    val pill = p.primaryContainer
    val count = options.size
    // R-81: no BoxWithConstraints; the gliding pill is placed in the draw phase from the
    // measured size, and the segments share the width through weight(1f).
    Row(
        modifier
            .fillMaxWidth()
            .height(48.dp * LocalDensity.current.fontScale.coerceAtLeast(1f))
            .graphicsLayer { alpha = if (enabled) 1f else 0.5f }
            .drawBehind { drawRoundRect(track, cornerRadius = CornerRadius(size.height / 2)) }
            .padding(4.dp)
            .drawBehind {
                if (index < 0) return@drawBehind
                val gapPx = gap.toPx()
                val segment = (size.width - gapPx * (count - 1)) / count
                drawRoundRect(
                    pill,
                    topLeft = Offset(segmentLeft(glide.value, segment, gapPx, size.width, layoutDirection), 0f),
                    size = Size(segment, size.height),
                    cornerRadius = CornerRadius(size.height / 2),
                )
            }
            .selectableGroup(),
        horizontalArrangement = Arrangement.spacedBy(gap),
    ) {
        options.forEachIndexed { i, (value, label) ->
            val active = i == index
            val fg = animatedColor(if (active) p.onPrimaryContainer else p.onSurfaceVariant, fast = true)
            val check = animateFloatAsState(if (active) 1f else 0f, PixelMotion.fastSpatial(), label = "check")
            Layout(
                content = {
                    PixelIcon("check", tint = p.onPrimaryContainer, size = 15.dp, weight = 700, modifier = Modifier.graphicsLayer {
                        alpha = check.value.coerceIn(0f, 1f)
                        scaleX = 0.4f + 0.6f * check.value
                        scaleY = 0.4f + 0.6f * check.value
                    })
                    PixelText(label, PixelType.labelMedium.copy(textAlign = TextAlign.Center), { fg.value }, maxLines = 2)
                },
                modifier = Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .clip(CircleShape)
                    // R-72: "selected" (not "disabled") for the active segment, as a radio group.
                    .selectable(
                        selected = active,
                        enabled = enabled,
                        role = Role.RadioButton,
                        indication = null,
                        interactionSource = remember { MutableInteractionSource() },
                    ) {
                        if (active) return@selectable
                        view.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
                        onSelect(value)
                    },
            ) { (tick, word), box ->
                val text = word.measure(box.copy(minWidth = 0, minHeight = 0))
                val mark = tick.measure(Constraints())
                // The tick's room follows a spring at layout time. Short of room, it goes and the word stays whole.
                val room = mark.width + 4.dp.roundToPx()
                val w = if (text.width + room + 16.dp.roundToPx() > box.maxWidth) 0 else (room * check.value.coerceIn(0f, 1.2f)).roundToInt()
                layout(box.maxWidth, box.maxHeight) {
                    val x = (box.maxWidth - w - text.width) / 2
                    if (w > 0) mark.placeRelative(x, (box.maxHeight - mark.height) / 2)
                    text.placeRelative(x + w, (box.maxHeight - text.height) / 2)
                }
            }
        }
    }
}

// MARK: - Rolling digits

/**
 * Per-character rolling text, the Compose twin of SwiftUI `.contentTransition(.numericText())`:
 * digits roll up when the value grows and down when it shrinks, on the default spatial spring.
 */
@Composable
fun RollingText(text: String, style: TextStyle, color: Color, modifier: Modifier = Modifier, countsDown: Boolean = false) {
    Row(modifier) {
        text.forEachIndexed { index, ch ->
            key(index) {
                AnimatedContent(
                    targetState = ch,
                    transitionSpec = {
                        val up = if (countsDown) targetState < initialState else targetState > initialState
                        val dir = if (up) 1 else -1
                        (slideInVertically(PixelMotion.defaultSpatial()) { it * dir } + fadeIn(PixelMotion.fastEffects()))
                            .togetherWith(slideOutVertically(PixelMotion.defaultSpatial()) { -it * dir } + fadeOut(PixelMotion.fastEffects()))
                            .using(SizeTransform(clip = true))
                    },
                    label = "roll",
                ) { c ->
                    PixelText(c.toString(), style, color)
                }
            }
        }
    }
}

@Composable
fun RollingNumber(value: Int, style: TextStyle, color: Color, modifier: Modifier = Modifier) {
    RollingText(if (value > 99) "99+" else value.toString(), style, color, modifier)
}

// MARK: - Status chip & pulse

/** Status dot that breathes while [pulsing]; the infinite transition is driven by frame time. */
@Composable
fun PulseDot(color: Color, pulsing: Boolean, modifier: Modifier = Modifier, size: Dp = 8.dp) {
    val reduce = reduceMotion()
    Box(modifier.size(size * 2), contentAlignment = Alignment.Center) {
        if (pulsing && !reduce) {
            val t = rememberInfiniteTransition(label = "pulse")
            val wave = t.animateFloat(0f, 1f, infiniteRepeatable(tween(1400, easing = LinearEasing), RepeatMode.Restart), label = "wave")
            Box(
                Modifier
                    .size(size * 2)
                    .drawBehind {
                        val w = wave.value
                        drawCircle(
                            color.copy(alpha = 0.45f * (1f - w)),
                            radius = this.size.minDimension / 2 * (0.5f + 0.5f * FastOutLinearInEasing.transform(w)),
                        )
                    },
            )
        }
        Box(Modifier.size(size).drawBehind { drawCircle(color) })
    }
}

@Composable
fun StatusChip(text: String, dot: Color, pulsing: Boolean = false, container: Color = LocalPixelPalette.current.surfaceContainerHigh) {
    val p = LocalPixelPalette.current
    Row(
        Modifier
            .drawBehind { drawRoundRect(container, cornerRadius = CornerRadius(size.height / 2)) }
            .padding(start = 4.dp, end = 12.dp, top = 2.dp, bottom = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        PulseDot(dot, pulsing, size = 7.dp)
        PixelText(text, PixelType.labelMedium, p.onSurfaceVariant, maxLines = 1)
    }
}

@Composable
fun SectionLabel(text: String, modifier: Modifier = Modifier) {
    PixelText(text.uppercase(), PixelType.labelSmall, LocalPixelPalette.current.onSurfaceVariant, modifier.padding(start = 4.dp, bottom = 2.dp))
}

// MARK: - Dialog

/** One button in a [PixelDialog]. */
data class DialogAction(val label: String, val role: PillRole = PillRole.Tonal, val onClick: () -> Unit)

/**
 * Confirmation dialog in the PixelOS style: 28dp card that scales in on the default spatial spring.
 * Used before anything that disconnects the Mac or forgets the pairing.
 */
@Composable
fun PixelDialog(
    icon: String,
    title: String,
    message: String,
    confirm: DialogAction,
    onDismiss: () -> Unit,
) {
    val p = LocalPixelPalette.current
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        val enter = remember { Animatable(0f) }
        LaunchedEffect(Unit) { enter.animateTo(1f, PixelMotion.defaultSpatial()) }
        Column(
            Modifier
                .padding(horizontal = 28.dp)
                .widthIn(max = 420.dp)
                .graphicsLayer {
                    val v = enter.value
                    alpha = v.coerceIn(0f, 1f)
                    scaleX = 0.9f + 0.1f * v
                    scaleY = 0.9f + 0.1f * v
                }
                .clip(RoundedCornerShape(28.dp))
                .background(p.surfaceContainerHigh)
                .padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            // Large text or a low screen: the words scroll, the answers stay in sight.
            Column(
                Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                CircleBadge(icon, highlighted = true, size = 52.dp, tint = if (confirm.role == PillRole.Destructive) p.error else p.primary)
                PixelText(title, PixelType.titleLarge.copy(textAlign = TextAlign.Center), p.onSurface)
                PixelText(message, PixelType.bodyMedium.copy(textAlign = TextAlign.Center), p.onSurfaceVariant)
            }
            Spacer(Modifier.height(4.dp))
            ButtonPair(
                { PixelPillButton("Cancel", it, role = PillRole.Tonal, onClick = onDismiss) },
                {
                    PixelPillButton(confirm.label, it, role = confirm.role) {
                        onDismiss()
                        confirm.onClick()
                    }
                },
            )
        }
    }
}

/** Buttons in a row that go on below where the row is full. */
@Composable
fun ButtonFlow(content: @Composable () -> Unit) =
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { content() }

/** Two buttons of the same width side by side, or one below the other where their words would break. */
@Composable
fun ButtonPair(first: @Composable (Modifier) -> Unit, second: @Composable (Modifier) -> Unit) {
    if (oneColumn) Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        first(Modifier.fillMaxWidth())
        second(Modifier.fillMaxWidth())
    } else Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        first(Modifier.weight(1f))
        second(Modifier.weight(1f))
    }
}

// MARK: - Overflow menu

data class MenuItem(val label: String, val icon: String, val destructive: Boolean = false, val onClick: () -> Unit)

/** Anchored menu that springs open from its top-end corner. */
@Composable
fun PixelMenu(expanded: Boolean, items: List<MenuItem>, onDismiss: () -> Unit) {
    if (!expanded) return
    val p = LocalPixelPalette.current
    val below = with(LocalDensity.current) { 52.dp.roundToPx() }
    Popup(
        alignment = Alignment.TopEnd,
        offset = IntOffset(0, below),
        onDismissRequest = onDismiss,
        properties = PopupProperties(focusable = true),
    ) {
        val enter = remember { Animatable(0f) }
        LaunchedEffect(Unit) { enter.animateTo(1f, PixelMotion.fastSpatial()) }
        Column(
            Modifier
                .padding(end = 4.dp)
                .width(IntrinsicSize.Max)
                .widthIn(min = 220.dp, max = 300.dp)
                .graphicsLayer {
                    val v = enter.value
                    alpha = v.coerceIn(0f, 1f)
                    scaleX = 0.85f + 0.15f * v
                    scaleY = 0.85f + 0.15f * v
                    transformOrigin = androidx.compose.ui.graphics.TransformOrigin(1f, 0f)
                }
                .pixelElevated(20.dp)
                .padding(vertical = 6.dp),
        ) {
            items.forEach { item ->
                val fg = if (item.destructive) p.error else p.onSurface
                Row(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp)
                        .clickable {
                            onDismiss()
                            item.onClick()
                        }
                        .padding(horizontal = 18.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    PixelIcon(item.icon, tint = fg, size = 20.dp)
                    PixelText(item.label, PixelType.labelLarge, fg)
                }
            }
        }
    }
}

/** Elevated tonal surface (menus, snackbars). */
@Composable
fun Modifier.pixelElevated(radius: Dp): Modifier {
    val p = LocalPixelPalette.current
    val shadow = Color.Black.copy(alpha = if (p.isDark) 0.5f else 0.2f)
    return this
        .shadow(12.dp, RoundedCornerShape(radius), ambientColor = shadow, spotColor = shadow)
        .clip(RoundedCornerShape(radius))
        .background(p.surfaceContainerHighest)
}

// MARK: - Security code

/**
 * The pairing security code as digit boxes, split after the third digit: the one renderer for
 * code pairing and QR pairing (R-83). Spoken as one code, not one node per digit (R-74).
 */
@Composable
fun SasCode(code: String) {
    val p = LocalPixelPalette.current
    val digit = PixelType.numeric(26, 700).upTo(SasDigit)
    Row(
        Modifier.fillMaxWidth().clearAndSetSemantics { contentDescription = UiText.sasCode(code) },
        horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
    ) {
        code.forEachIndexed { i, ch ->
            if (i == 3) Spacer(Modifier.width(8.dp))
            Box(
                Modifier
                    .weight(1f, fill = false)
                    .widthIn(max = 40.dp)
                    .fillMaxWidth()
                    .height(54.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .background(p.primaryContainer),
                contentAlignment = Alignment.Center,
            ) {
                PixelText(ch.toString(), digit, p.onPrimaryContainer)
            }
        }
    }
}

/** Six digits stand side by side on a 320 dp screen, in boxes of 27 dp: with large text they stop growing here. */
internal val SasDigit = 34.dp

/** The security code after pairing, and the way out when the computer shows another one. */
@Composable
fun SasCheck(code: String, onUnpair: () -> Unit) {
    val p = LocalPixelPalette.current
    val line = PixelType.bodyMedium.copy(textAlign = TextAlign.Center)
    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        PixelText("Your computer should show the same code:", line, p.onSurfaceVariant)
        SasCode(code)
        PixelText("Different on the computer? Tap Unpair.", line, p.onSurfaceVariant)
        PixelPillButton("Unpair", icon = "link_off", height = 48.dp, onClick = onUnpair)
    }
}
