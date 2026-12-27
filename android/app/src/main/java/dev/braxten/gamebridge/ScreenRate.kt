// The screen's fastest picture rate, and asking Android for it while a game plays.
//
// Used by IosGameActivity. Uses the activity's display and window only.
// Main parts, in order: finding the fastest mode, its rate, and asking for it.

package dev.braxten.gamebridge

import android.app.Activity
import android.view.Display

private const val USUAL_RATE = 60f

/** The screen's fastest mode at its current resolution. */
private fun Activity.topMode(): Display.Mode? {
    val display = display ?: return null
    val now = display.mode
    return display.supportedModes
        .filter { it.physicalWidth == now.physicalWidth && it.physicalHeight == now.physicalHeight }
        .maxByOrNull { it.refreshRate }
}

/** Pictures a second, as a whole number. */
internal fun Activity.topScreenRate(): Int = Math.round(topMode()?.refreshRate ?: USUAL_RATE)

/** Asks for the fastest mode: games are told of that rate, and their frame limits follow it. */
internal fun Activity.useTopScreenRate() {
    val mode = topMode() ?: return
    window.attributes = window.attributes.apply { preferredDisplayModeId = mode.modeId }
}
