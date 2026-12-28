// The game's fingers on a web page, handed to Android's web viewer as touches of its own.
// Used by IosWebPage.kt. The game says which of its views a finger is on (web_pages/touches.rs).
// Main parts: finger (one change of one finger) and send.

package dev.braxten.gamebridge

import android.os.SystemClock
import android.view.InputDevice
import android.view.MotionEvent
import android.view.MotionEvent.PointerCoords
import android.view.MotionEvent.PointerProperties
import android.view.View

/** Keeps the fingers on `viewer`, in the order they came. */
internal class IosWebTouches(
    private val viewer: View,
    private val density: Float,
) {
    private class Finger(
        val name: String,
        val id: Int,
        var x: Float,
        var y: Float,
    )

    private val fingers = ArrayList<Finger>()
    private var firstDown = 0L

    /** Finger `name` "began", "moved", "ended" or was "cancelled" at `x`, `y` of the page's points. */
    fun finger(
        phase: String,
        name: String,
        x: Float,
        y: Float,
    ) {
        var place = fingers.indexOfFirst { it.name == name }
        if (phase == "began" && place < 0) {
            val id = generateSequence(0) { it + 1 }.first { id -> fingers.none { it.id == id } }
            fingers.add(Finger(name, id, x * density, y * density))
            place = fingers.lastIndex
            if (place == 0) firstDown = SystemClock.uptimeMillis()
            send(if (place == 0) MotionEvent.ACTION_DOWN else pointer(MotionEvent.ACTION_POINTER_DOWN, place))
            return
        }
        if (place < 0) return
        fingers[place].x = x * density
        fingers[place].y = y * density
        when (phase) {
            "moved" -> {
                send(MotionEvent.ACTION_MOVE)
            }

            "ended" -> {
                send(if (fingers.size == 1) MotionEvent.ACTION_UP else pointer(MotionEvent.ACTION_POINTER_UP, place))
                fingers.removeAt(place)
            }

            // The game took the touch for something else: Android knows this only for all fingers.
            else -> {
                send(MotionEvent.ACTION_CANCEL)
                fingers.clear()
            }
        }
    }

    private fun pointer(
        action: Int,
        place: Int,
    ) = action or (place shl MotionEvent.ACTION_POINTER_INDEX_SHIFT)

    private fun send(action: Int) {
        val names =
            Array(fingers.size) {
                PointerProperties().apply {
                    id = fingers[it].id
                    toolType = MotionEvent.TOOL_TYPE_FINGER
                }
            }
        val places =
            Array(fingers.size) {
                PointerCoords().apply {
                    x = fingers[it].x
                    y = fingers[it].y
                    pressure = 1f
                    size = 1f
                }
            }
        val event =
            MotionEvent.obtain(
                firstDown,
                SystemClock.uptimeMillis(),
                action,
                fingers.size,
                names,
                places,
                0,
                0,
                1f,
                1f,
                0,
                0,
                InputDevice.SOURCE_TOUCHSCREEN,
                0,
            )
        viewer.dispatchTouchEvent(event)
        event.recycle()
    }
}
