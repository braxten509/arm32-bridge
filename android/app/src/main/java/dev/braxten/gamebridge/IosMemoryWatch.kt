// Notices that the phone runs out of memory while an iPhone game is on screen.
//
// Used by IosGameActivity, which then sends the game an iPhone's memory warning. Newer Androids no
// longer tell apps on screen, so it also looks by itself now and then. Main parts, in order: `start`
// and `stop`, `told` (Android's own word), and the look.
package dev.braxten.gamebridge

import android.app.ActivityManager
import android.content.ComponentCallbacks2
import android.content.Context
import android.os.Build
import android.os.Handler

internal class IosMemoryWatch(
    private val context: Context,
    private val handler: Handler,
    private val low: () -> Unit,
) {
    private companion object {
        const val MILLISECONDS_BETWEEN_LOOKS = 30_000L

        /** The first Android that says nothing to an app on screen. */
        const val SILENT_ANDROID = 34
    }

    private val look =
        object : Runnable {
            override fun run() {
                val info = ActivityManager.MemoryInfo()
                context.getSystemService(ActivityManager::class.java)?.getMemoryInfo(info)
                if (info.lowMemory) low()
                handler.postDelayed(this, MILLISECONDS_BETWEEN_LOOKS)
            }
        }

    fun start() {
        stop()
        if (Build.VERSION.SDK_INT >= SILENT_ANDROID) handler.postDelayed(look, MILLISECONDS_BETWEEN_LOOKS)
    }

    fun stop() = handler.removeCallbacks(look)

    @Suppress("DEPRECATION")
    fun told(level: Int) {
        val whileOnScreen = ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW until ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN
        if (level in whileOnScreen) low()
    }
}
