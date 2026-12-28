// The part of the iPhone game screen that serves the phone's services: their calls, answers and life.
//
// Used by IosGameActivity.kt, which is built on it. The game calls phoneService and phoneServiceNow by name
// (ios/src/loader/android_services.rs). Uses IosPhoneServices.kt.
//
// Main parts: the game's two calls, starting the services, and the screen events they hear.

package dev.braxten.gamebridge

import android.app.Activity
import android.content.Intent
import java.io.File

/** An activity with the phone's services. */
abstract class IosServicesActivity : Activity() {
    /** Notifications, links, sharing and the other services of the phone. */
    private val phoneServices by lazy { IosPhoneServices(this) }

    /** Called by the game (any thread): something for one of the phone's services. */
    @Suppress("unused")
    fun phoneService(
        service: String,
        command: String,
        words: String,
        bytes: ByteArray?,
        request: Long,
    ) = runOnUiThread { phoneServices.command(service, command, words, bytes, request) }

    /** Called by the game (any thread), which waits for the answer. */
    @Suppress("unused")
    fun phoneServiceNow(
        service: String,
        command: String,
        words: String,
    ): String? = phoneServices.now(service, command, words)

    /** Tells the game, just before it starts, which services there are. */
    internal fun startPhoneServices(
        gameId: String,
        app: File,
        home: File,
        isResumed: Boolean,
    ) = phoneServices.start(gameId, app, home, isResumed)

    /** The screen was opened or brought to the front with this request. */
    internal fun tellPhoneServices(intent: Intent) = phoneServices.opened(intent)

    override fun onActivityResult(
        request: Int,
        result: Int,
        data: Intent?,
    ) {
        if (!phoneServices.result(request, result, data)) super.onActivityResult(request, result, data)
    }

    override fun onRequestPermissionsResult(
        request: Int,
        permissions: Array<out String>,
        results: IntArray,
    ) {
        if (!phoneServices.answered(request, permissions, results)) {
            super.onRequestPermissionsResult(request, permissions, results)
        }
    }

    override fun onPause() {
        super.onPause()
        phoneServices.pause()
    }

    override fun onResume() {
        super.onResume()
        phoneServices.resume()
    }

    override fun onDestroy() {
        phoneServices.close()
        super.onDestroy()
    }
}
