// The part of the iPhone game screen that serves the phone's services: their calls, answers and life.
//
// Used by IosGameActivity.kt, which is built on it. The game calls phoneService and phoneServiceNow by name
// (ios/src/loader/android_services.rs). Uses IosPhoneServices.kt.
//
// Main parts: the game's two calls, starting the services, and the screen events they hear.

package dev.braxten.gamebridge

import android.app.Activity
import android.content.Intent
import android.os.Handler
import android.os.Looper
import java.io.File

/** An activity with the phone's services, kept alive across activity rebuilds in the same process. */
abstract class IosServicesActivity : Activity() {
    /** Notifications, links, sharing and the other services of the phone. */
    private val phoneServices: IosPhoneServices
        get() = sharedServices ?: IosPhoneServices(this).also { sharedServices = it }

    /** Called by the game (any thread): something for one of the phone's services. */
    @Suppress("unused")
    fun phoneService(
        service: String,
        command: String,
        words: String,
        bytes: ByteArray?,
        request: Long,
    ) {
        mainLooperHandler.post {
            val services = sharedServices
            if (services != null) {
                services.command(service, command, words, bytes, request)
            } else if (request != 0L) {
                IosServiceNatives.news(service, request, "cancelled", "", null)
            }
        }
    }

    /** Called by the game (any thread), which waits for the answer. */
    @Suppress("unused")
    fun phoneServiceNow(
        service: String,
        command: String,
        words: String,
    ): String? = sharedServices?.now(service, command, words)

    /** Tells the game, just before it starts, which services there are. */
    internal fun startPhoneServices(
        gameId: String,
        app: File,
        home: File,
        isResumed: Boolean,
    ) {
        activeOwner = this
        phoneServices.start(gameId, app, home, isResumed)
    }

    /** Reattaches running services to a rebuilt activity without losing pending requests. */
    internal fun rebindPhoneServices(isResumed: Boolean) {
        activeOwner = this
        sharedServices?.rebind(this, isResumed)
    }

    /** The screen was opened or brought to the front with this request. */
    internal fun tellPhoneServices(intent: Intent) = phoneServices.opened(intent)

    override fun onActivityResult(
        request: Int,
        result: Int,
        data: Intent?,
    ) {
        if (sharedServices?.result(request, result, data) != true) super.onActivityResult(request, result, data)
    }

    override fun onRequestPermissionsResult(
        request: Int,
        permissions: Array<out String>,
        results: IntArray,
    ) {
        if (sharedServices?.answered(request, permissions, results) != true) {
            super.onRequestPermissionsResult(request, permissions, results)
        }
    }

    override fun onPause() {
        super.onPause()
        if (activeOwner === this) sharedServices?.pause()
    }

    override fun onResume() {
        super.onResume()
        if (activeOwner === this) sharedServices?.resume()
    }

    override fun onDestroy() {
        if (activeOwner === this) {
            if (isFinishing) {
                sharedServices?.close()
                sharedServices = null
            } else {
                sharedServices?.detachForRebuild()
            }
            activeOwner = null
        }
        super.onDestroy()
    }

    private companion object {
        val mainLooperHandler = Handler(Looper.getMainLooper())
        var sharedServices: IosPhoneServices? = null
        var activeOwner: IosServicesActivity? = null
    }
}
