// The round button that searches the phone for games again.
// Used by the title bar in MainScreen.kt. Uses the colors in MainActivity.kt.
// Main parts: RefreshButton (the button) and RefreshIcon (its turning arrow).

package dev.braxten.gamebridge

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.unit.dp
import kotlin.math.floor

/** The round "search the phone again" button next to the title; dimmed while a search runs. */
@Composable
internal fun MainActivity.RefreshButton(
    enabled: Boolean,
    spinning: Boolean,
    onClick: () -> Unit,
) {
    // Turns while a search runs, counterclockwise like the arrow points; when it ends, the turn
    // finishes instead of jumping back.
    val turn = remember { Animatable(0f) }
    LaunchedEffect(spinning) {
        if (spinning) {
            while (true) turn.animateTo(turn.value - 360f, tween(SPIN_MILLIS, easing = LinearEasing))
        } else {
            val end = floor(turn.value / 360f) * 360f
            turn.animateTo(end, tween(((turn.value - end) / 360f * SPIN_MILLIS).toInt(), easing = LinearEasing))
            turn.snapTo(0f)
        }
    }
    Box(
        Modifier
            .size(
                40.dp,
            ).clip(CircleShape)
            .background(CardColor)
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        RefreshIcon(if (enabled || spinning) AccentText else Muted, turn.value)
    }
}

/**
 * A circle arrow drawn by hand: a font's arrow sign sits off-center and is too thin. The
 * whole shape (ring plus arrowhead) is centered, so the arrowhead doesn't pull it up and right.
 * It turns `degrees` around the ring's own middle, which then sits still; turning the whole
 * drawing would swing the ring around the button's middle by that centering shift.
 */
@Composable
internal fun MainActivity.RefreshIcon(
    color: Color,
    degrees: Float = 0f,
) {
    Canvas(Modifier.size(24.dp)) {
        val stroke = 2.8.dp.toPx()
        val head = 5.5.dp.toPx()
        val radius = (size.minDimension - stroke) / 2 - 2.5.dp.toPx()
        val start = Math.toRadians(-60.0)
        val tip =
            Offset(
                center.x + radius * Math.cos(start).toFloat(),
                center.y + radius * Math.sin(start).toFloat(),
            )
        // The arrowhead points back along the ring from where it starts.
        val forward = Offset(Math.sin(start).toFloat(), -Math.cos(start).toFloat())
        val outward = Offset(Math.cos(start).toFloat(), Math.sin(start).toFloat())
        val corners = listOf(tip + forward * head, tip + outward * (head * 0.75f), tip - outward * (head * 0.75f))
        val xs = corners.map { it.x } + listOf(center.x - radius - stroke / 2, center.x + radius + stroke / 2)
        val ys = corners.map { it.y } + listOf(center.y - radius - stroke / 2, center.y + radius + stroke / 2)
        translate(center.x - (xs.min() + xs.max()) / 2, center.y - (ys.min() + ys.max()) / 2) {
            rotate(degrees, pivot = center) {
                drawArc(
                    color,
                    startAngle = -60f,
                    sweepAngle = 290f,
                    useCenter = false,
                    topLeft = Offset(center.x - radius, center.y - radius),
                    size = Size(radius * 2, radius * 2),
                    style = Stroke(stroke, cap = StrokeCap.Round),
                )
                drawPath(
                    Path().apply {
                        moveTo(corners[0].x, corners[0].y)
                        lineTo(corners[1].x, corners[1].y)
                        lineTo(corners[2].x, corners[2].y)
                        close()
                    },
                    color,
                )
            }
        }
    }
}
