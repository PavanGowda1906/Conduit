package com.conduit.companion.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.interaction.Interaction
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.DrawModifierNode
import kotlinx.coroutines.launch

/**
 * R-73: press compression as an indication. The press state is followed inside a modifier node
 * and the scale is applied in the draw phase, so a press or release no longer recomposes the
 * enclosing screen (the old `collectIsPressedAsState` read it during composition). Being a real
 * indication, it also composes with `toggleable` / `selectable`.
 */
data class PressScale(val pressedScale: Float = 0.97f) : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode = PressScaleNode(interactionSource, pressedScale)
}

private class PressScaleNode(
    private val source: InteractionSource,
    private val pressedScale: Float,
) : Modifier.Node(), DrawModifierNode {
    private val scale = Animatable(1f)
    private val tracker = PressTracker(pressedScale)

    override fun onAttach() {
        coroutineScope.launch {
            source.interactions.collect { interaction ->
                val target = tracker.on(interaction) ?: return@collect
                launch {
                    val spec = if (target < 1f) PixelMotion.fastEffects<Float>() else PixelMotion.fastSpatial()
                    scale.animateTo(target, spec)
                }
            }
        }
    }

    override fun ContentDrawScope.draw() {
        val s = scale.value
        if (s == 1f) {
            drawContent()
        } else {
            scale(s) { this@draw.drawContent() }
        }
    }
}

/** Pure press bookkeeping (several pointers may press at once); unit-tested on the JVM. */
internal class PressTracker(private val pressedScale: Float) {
    private val presses = ArrayList<PressInteraction.Press>(2)

    /** The new target scale, or null when this interaction does not change it. */
    fun on(interaction: Interaction): Float? {
        val before = presses.isNotEmpty()
        when (interaction) {
            is PressInteraction.Press -> presses += interaction
            is PressInteraction.Release -> presses -= interaction.press
            is PressInteraction.Cancel -> presses -= interaction.press
            else -> return null
        }
        val after = presses.isNotEmpty()
        if (before == after) return null
        return if (after) pressedScale else 1f
    }
}
