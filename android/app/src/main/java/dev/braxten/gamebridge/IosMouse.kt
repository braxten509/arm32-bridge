// Forwards a mouse or trackpad to the iPhone pointer bridge and changes Android's pointer icon for it.
// Used by IosGameActivity. Reads MotionEvent's source, tool type, meta keys and buttons.
// Hovering comes as generic motion; presses and drags come as touches, which the game gets as well.

package dev.braxten.gamebridge

import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.PointerIcon
import android.view.View

private const val MOUSE_HOVER = 0
private const val MOUSE_GONE = 1
private const val MOUSE_DOWN = 2
private const val MOUSE_DRAG = 3
private const val MOUSE_UP = 4

// UIKeyModifierFlags, as iOS numbers them.
private const val FLAG_SHIFT = 1 shl 17
private const val FLAG_CONTROL = 1 shl 18
private const val FLAG_ALTERNATE = 1 shl 19
private const val FLAG_COMMAND = 1 shl 20

private const val ICON_HIDDEN = 1
private const val ICON_TEXT = 2
private const val ICON_SIDEWAYS_TEXT = 3

private fun modifierFlags(meta: Int): Int {
    var flags = 0
    if (meta and KeyEvent.META_SHIFT_ON != 0) flags = flags or FLAG_SHIFT
    if (meta and KeyEvent.META_CTRL_ON != 0) flags = flags or FLAG_CONTROL
    if (meta and KeyEvent.META_ALT_ON != 0) flags = flags or FLAG_ALTERNATE
    if (meta and KeyEvent.META_META_ON != 0) flags = flags or FLAG_COMMAND
    return flags
}

/** True when the event was a mouse hovering, which this handles. */
internal fun forwardIosHover(
    event: MotionEvent,
    deliver: (Int, Float, Float, Int) -> Unit,
): Boolean {
    if (!event.isFromSource(InputDevice.SOURCE_MOUSE)) return false
    val phase =
        when (event.actionMasked) {
            MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> MOUSE_HOVER
            MotionEvent.ACTION_HOVER_EXIT -> MOUSE_GONE
            else -> return false
        }
    deliver(phase, event.x, event.y, modifierFlags(event.metaState))
    return true
}

/** Tells the pointer bridge when a touch is a mouse's button. */
internal fun forwardIosMouseButton(
    event: MotionEvent,
    deliver: (Int, Float, Float, Int) -> Unit,
) {
    if (event.getToolType(0) != MotionEvent.TOOL_TYPE_MOUSE) return
    val phase =
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> MOUSE_DOWN
            MotionEvent.ACTION_MOVE -> MOUSE_DRAG
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> MOUSE_UP
            else -> return
        }
    deliver(phase, event.x, event.y, modifierFlags(event.metaState))
}

/** Shows the pointer the game's pointer style asks for: 0 the arrow, 1 none, 2 and 3 text cursors. */
internal fun showIosPointer(
    view: View,
    icon: Int,
) {
    val type =
        when (icon) {
            ICON_HIDDEN -> PointerIcon.TYPE_NULL
            ICON_TEXT -> PointerIcon.TYPE_TEXT
            ICON_SIDEWAYS_TEXT -> PointerIcon.TYPE_VERTICAL_TEXT
            else -> PointerIcon.TYPE_ARROW
        }
    view.pointerIcon = PointerIcon.getSystemIcon(view.context, type)
}
