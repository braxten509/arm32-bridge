// Tells the game each way its screen comes to face, half turns included.
//
// Used by IosGameActivity.kt, which starts and stops the watch with the screen. Uses iosDisplayOrientation
// (IosAccessibility.kt) and Android's DisplayManager: a half turn keeps the size, so no other call reports it.
//
// Main parts: what was last told, the one path to the game (`surface`), and the watch for half turns.

package dev.braxten.gamebridge

import android.app.Activity
import android.hardware.display.DisplayManager
import android.os.Handler
import android.os.Looper
import android.view.Surface

/** Keeps how the screen last faced, so that [turned] hears only of changes. Runs on the screen's own thread. */
internal class IosScreenTurns(
    private val activity: Activity,
    private val turned: (width: Int, height: Int, orientation: Int) -> Unit,
) : DisplayManager.DisplayListener {
    private var width = 0
    private var height = 0
    private var orientation = 0
    private var rotation = Surface.ROTATION_0

    private val displays get() = activity.getSystemService(DisplayManager::class.java)

    /** The surface has this size, or the display turned: the game is told if anything differs, and at its start. */
    fun surface(
        width: Int,
        height: Int,
    ) {
        val before = Triple(this.width, this.height, orientation)
        keep(width, height)
        if (before != Triple(width, height, orientation)) turned(width, height, orientation)
    }

    /** Tells the game its initial surface size and single decided starting orientation. */
    fun start(
        width: Int,
        height: Int,
        orientation: Int,
    ) {
        this.width = width
        this.height = height
        this.orientation = orientation
        rotation = currentRotation()
        turned(width, height, orientation)
    }

    /** Watches for half turns; one made while the screen was away is told at once. */
    fun start() {
        displays?.registerDisplayListener(this, Handler(Looper.getMainLooper()))
        tellHalfTurn()
    }

    fun stop() {
        displays?.unregisterDisplayListener(this)
    }

    override fun onDisplayAdded(displayId: Int) {}

    override fun onDisplayRemoved(displayId: Int) {}

    override fun onDisplayChanged(displayId: Int) {
        if (displayId == activity.display?.displayId) tellHalfTurn()
    }

    /** A quarter turn changes the surface's size and arrives with it; a half turn shows only in the rotation. */
    private fun tellHalfTurn() {
        if (width > 0 && (currentRotation() - rotation + 4) % 4 == Surface.ROTATION_180) surface(width, height)
    }

    private fun currentRotation() = activity.display?.rotation ?: Surface.ROTATION_0

    private fun keep(
        width: Int,
        height: Int,
    ) {
        this.width = width
        this.height = height
        orientation = iosDisplayOrientation(activity, width, height)
        rotation = currentRotation()
    }
}
