// Tells an iPhone game where its sound goes and when a phone call or another app takes the sound.
//
// Used by IosGameActivity while the game is on screen. Uses Android's AudioManager. Main parts, in
// order: watching, calls and lost focus, a movie's own focus, and the route.
package dev.braxten.gamebridge

import android.app.Activity
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Handler
import android.widget.VideoView

internal class IosAudioSession(
    activity: Activity,
    private val interruption: (Boolean, Boolean) -> Unit,
    private val routeChanged: (Int, Int, Int) -> Unit,
) {
    private val audio = activity.getSystemService(AudioManager::class.java)
    private val executor = activity.mainExecutor
    private val handler = Handler(activity.mainLooper)
    private val gameSound = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME).build()
    private val movieSound =
        AudioAttributes
            .Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
            .build()
    private var watching = false
    private var call = false
    private var focusLost = false
    private var movieFocus: AudioFocusRequest? = null
    private var selected: AudioDeviceInfo? = null
    var interrupted = false
        private set

    private val modes = AudioManager.OnModeChangedListener { mode -> updateCall(mode) }
    private val devices =
        object : AudioDeviceCallback() {
            override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) = refreshRoute()

            override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) {
                refreshRoute(removed.any { it.id == selected?.id })
            }
        }

    fun startWatching() {
        val manager = audio ?: return
        if (!watching) {
            watching = true
            manager.addOnModeChangedListener(executor, modes)
            manager.registerAudioDeviceCallback(devices, handler)
        }
        updateCall(manager.mode)
        refreshRoute()
    }

    fun stopWatching() {
        val manager = audio ?: return
        if (!watching) return
        watching = false
        manager.removeOnModeChangedListener(modes)
        manager.unregisterAudioDeviceCallback(devices)
    }

    private fun updateCall(mode: Int) {
        call =
            mode == AudioManager.MODE_RINGTONE ||
            mode == AudioManager.MODE_IN_CALL ||
            mode == AudioManager.MODE_IN_COMMUNICATION ||
            mode == AudioManager.MODE_CALL_SCREENING
        updateInterruption(true)
    }

    private fun updateInterruption(resume: Boolean) {
        val blocked = call || focusLost
        if (interrupted == blocked) return
        interrupted = blocked
        interruption(blocked, !blocked && resume)
    }

    fun openMovie(view: VideoView) {
        val manager = audio ?: return
        // Own the same request VideoView would make so we can receive its focus callbacks.
        view.setAudioFocusRequest(AudioManager.AUDIOFOCUS_NONE)
        val request =
            AudioFocusRequest
                .Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(movieSound)
                .setWillPauseWhenDucked(true)
                .setOnAudioFocusChangeListener({ change ->
                    if (movieFocus != null) {
                        focusLost = change < 0
                        updateInterruption(change > 0)
                    }
                }, handler)
                .build()
        movieFocus = request
        manager.requestAudioFocus(request)
    }

    fun closeMovie() {
        val request = movieFocus ?: return
        movieFocus = null
        audio?.abandonAudioFocusRequest(request)
        focusLost = false
        updateInterruption(false)
    }

    private fun refreshRoute(removed: Boolean = false) {
        val route = audio?.getAudioDevicesForAttributes(gameSound)?.firstOrNull() ?: return
        val old = selected
        if (old?.id == route.id && old.type == route.type) return
        selected = route
        val kind =
            when (route.type) {
                AudioDeviceInfo.TYPE_WIRED_HEADSET,
                AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
                AudioDeviceInfo.TYPE_USB_HEADSET,
                -> 2

                AudioDeviceInfo.TYPE_BLUETOOTH_A2DP -> 3

                AudioDeviceInfo.TYPE_BLUETOOTH_SCO -> 4

                AudioDeviceInfo.TYPE_BLE_HEADSET,
                AudioDeviceInfo.TYPE_BLE_SPEAKER,
                AudioDeviceInfo.TYPE_BLE_BROADCAST,
                -> 5

                AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> 6

                AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_ACCESSORY -> 7

                AudioDeviceInfo.TYPE_HDMI, AudioDeviceInfo.TYPE_HDMI_ARC, AudioDeviceInfo.TYPE_HDMI_EARC -> 8

                else -> 1
            }
        val reason =
            if (old == null) {
                0
            } else if (removed) {
                2
            } else {
                1
            }
        routeChanged(kind, route.id, reason)
    }
}
