// Reads Android accessibility switches, maps focus keys, and maps iOS orientations for IosGameActivity.
// Used by IosGameActivity. Uses Android AccessibilityManager, CaptioningManager, ActivityManager, and Settings.
// Main parts, in order: accessibility switches bitmask, focus key mapping, and screen orientation mapping.

package dev.braxten.gamebridge

import android.app.Activity
import android.app.ActivityManager
import android.content.Context
import android.content.pm.ActivityInfo
import android.os.Build
import android.provider.Settings
import android.view.KeyEvent
import android.view.Surface
import android.view.View
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.CaptioningManager

/** The phone's accessibility switches, as the bits iPhone apps are told of them. */
internal fun iosAccessibilitySwitches(context: Context): Int {
    val resolver = context.contentResolver

    fun secure(name: String) = Settings.Secure.getInt(resolver, name, 0)

    val reader = context.getSystemService(AccessibilityManager::class.java)
    val captions = context.getSystemService(CaptioningManager::class.java)
    val tasks = context.getSystemService(ActivityManager::class.java)
    val bold =
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            context.resources.configuration.fontWeightAdjustment in 1 until Int.MAX_VALUE
    val switches =
        listOf(
            reader?.isTouchExplorationEnabled == true,
            bold,
            secure("accessibility_display_inversion_enabled") == 1,
            secure("accessibility_display_daltonizer_enabled") == 1 && secure("accessibility_display_daltonizer") == 0,
            Settings.Global.getFloat(resolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f,
            captions?.isEnabled == true,
            Settings.System.getInt(resolver, "master_mono", 0) == 1,
            secure("high_text_contrast_enabled") == 1,
            tasks?.lockTaskModeState != ActivityManager.LOCK_TASK_MODE_NONE,
        )
    return switches.foldIndexed(0) { place, bits, on -> if (on) bits or (1 shl place) else bits }
}

/** Maps a hardware key press to the focus direction code expected by the iOS focus system. */
internal fun forwardIosFocusKey(
    event: KeyEvent,
    deliver: (Int) -> Unit,
) {
    val key =
        when (event.keyCode) {
            KeyEvent.KEYCODE_DPAD_UP -> 1
            KeyEvent.KEYCODE_DPAD_DOWN -> 2
            KeyEvent.KEYCODE_DPAD_LEFT -> 3
            KeyEvent.KEYCODE_DPAD_RIGHT -> 4
            KeyEvent.KEYCODE_TAB -> if (event.isShiftPressed) 6 else 5
            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> 7
            KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_BUTTON_A -> 7
            else -> return
        }
    deliver(key)
}

/** Announces words through Android's screen reader on the given view. */
@Suppress("DEPRECATION")
internal fun announceIosWords(
    view: View,
    words: String,
) {
    view.announceForAccessibility(words)
}

/**
 * Maps the game's screen request to an Android ActivityInfo constant: 1..4 one way, 5 either sideways
 * side, 6 either upright side, 7 upright or sideways, 8 all four ways (5..8 follow the phone's
 * rotation lock), 0 locked, else as the game was started.
 */
internal fun iosOrientationFor(
    orientation: Int,
    launchOrientation: Int,
): Int =
    when (orientation) {
        1 -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        2 -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_PORTRAIT
        3 -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        4 -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE
        5 -> ActivityInfo.SCREEN_ORIENTATION_USER_LANDSCAPE
        6 -> ActivityInfo.SCREEN_ORIENTATION_USER_PORTRAIT
        7 -> ActivityInfo.SCREEN_ORIENTATION_USER
        8 -> ActivityInfo.SCREEN_ORIENTATION_FULL_USER
        0 -> ActivityInfo.SCREEN_ORIENTATION_LOCKED
        else -> launchOrientation
    }

/** Maps Android's current display rotation and surface shape to iOS `UIInterfaceOrientation` (1..4). */
internal fun iosDisplayOrientation(
    activity: Activity,
    width: Int,
    height: Int,
): Int {
    val rotation = activity.display?.rotation ?: Surface.ROTATION_0
    return if (width > height) {
        if (rotation == Surface.ROTATION_270 || rotation == Surface.ROTATION_180) 4 else 3
    } else {
        if (rotation == Surface.ROTATION_180 || rotation == Surface.ROTATION_270) 2 else 1
    }
}
