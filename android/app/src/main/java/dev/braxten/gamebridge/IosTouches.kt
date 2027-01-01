// Forwards Android pointer changes to the iPhone touch bridge.
// Used by IosGameActivity. Reads MotionEvent's current and historical samples.
// Keeps pointer edges in order and passes move history alongside the current sample.

package dev.braxten.gamebridge

import android.view.MotionEvent

private const val TOUCH_BEGAN = 0
private const val TOUCH_MOVED = 1
private const val TOUCH_ENDED = 3
private const val TOUCH_CANCELLED = 4
private const val SAMPLE_FIELDS = 3

internal fun forwardIosTouches(
    event: MotionEvent,
    deliver: (Int, Int, Float, Float, Long, DoubleArray?, Boolean) -> Unit,
) {
    val action = event.actionMasked
    val cancelledUp =
        (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP) &&
            (event.flags and MotionEvent.FLAG_CANCELED) != 0
    val phase =
        when {
            cancelledUp -> TOUCH_CANCELLED
            action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN -> TOUCH_BEGAN
            action == MotionEvent.ACTION_MOVE -> TOUCH_MOVED
            action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP -> TOUCH_ENDED
            action == MotionEvent.ACTION_CANCEL -> TOUCH_CANCELLED
            else -> return
        }
    val fingers =
        if (action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_CANCEL) {
            0 until event.pointerCount
        } else {
            event.actionIndex..event.actionIndex
        }
    for (finger in fingers) {
        val history =
            if (phase == TOUCH_MOVED && event.historySize > 0) {
                motionHistory(event, finger)
            } else {
                null
            }
        deliver(
            event.getPointerId(finger),
            phase,
            event.getX(finger),
            event.getY(finger),
            event.eventTime,
            history,
            finger == fingers.last,
        )
    }
}

private fun motionHistory(
    event: MotionEvent,
    finger: Int,
): DoubleArray =
    DoubleArray(event.historySize * SAMPLE_FIELDS).also { samples ->
        for (sample in 0 until event.historySize) {
            val offset = sample * SAMPLE_FIELDS
            samples[offset] = event.getHistoricalX(finger, sample).toDouble()
            samples[offset + 1] = event.getHistoricalY(finger, sample).toDouble()
            samples[offset + 2] = event.getHistoricalEventTime(sample).toDouble()
        }
    }
