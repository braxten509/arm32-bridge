// Hands the keys of a real keyboard, and a stylus's buttons, to an iPhone game.
//
// Used by IosGameActivity before anything on the screen sees a key. Uses Android's KeyEvent only.
// Main parts, in order: what is sent of a key, and which keys are sent.

package dev.braxten.gamebridge

import android.view.InputDevice
import android.view.KeyEvent

/** Tells the game of a key: its letter with all the keys held, and with only those that make another letter. */
private external fun nativeKey(
    code: Int,
    down: Boolean,
    repeated: Boolean,
    cancelled: Boolean,
    held: Int,
    letter: Int,
    plain: Int,
)

/** Sends the key if it is the game's; the phone keeps its own keys, such as back and volume. */
internal fun forwardIosKey(event: KeyEvent): Boolean {
    val device = event.device ?: return false
    val typing = !device.isVirtual && device.keyboardType == InputDevice.KEYBOARD_TYPE_ALPHABETIC
    // A stylus's buttons stand for the Apple Pencil's double tap and squeeze.
    val stylus = event.keyCode in KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY..KeyEvent.KEYCODE_STYLUS_BUTTON_TAIL
    if (!(typing || stylus) || event.isSystem || event.flags and KeyEvent.FLAG_SOFT_KEYBOARD != 0) return false
    if (event.action != KeyEvent.ACTION_DOWN && event.action != KeyEvent.ACTION_UP) return false
    val shifts =
        event.metaState and (KeyEvent.META_SHIFT_MASK or KeyEvent.META_CAPS_LOCK_ON or KeyEvent.META_NUM_LOCK_ON)
    nativeKey(
        event.keyCode,
        event.action == KeyEvent.ACTION_DOWN,
        event.repeatCount > 0,
        event.flags and KeyEvent.FLAG_CANCELED != 0,
        event.metaState,
        event.unicodeChar,
        event.getUnicodeChar(shifts),
    )
    return true
}
