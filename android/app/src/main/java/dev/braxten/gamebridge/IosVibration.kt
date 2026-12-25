// Makes the phone or a game controller vibrate for an iPhone game.
// Used by IosGameActivity.kt; the Rust iPhone layer (haptics/output.rs) says what should be felt from now on.
// Uses Android's vibrator services. Main parts: allow and close, feel (replaces what is felt), and the vibration made for it.

package dev.braxten.gamebridge

import android.content.Context
import android.os.Build
import android.os.CombinedVibration
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.view.InputDevice
import java.util.concurrent.Executors
import kotlin.math.roundToInt

/** Plays taps and buzzes on the phone (device -1) or on a controller. Safe to call from any thread. */
class IosVibration(
    context: Context,
) {
    companion object {
        private const val PHONE = -1
        private const val STRONGEST = 255

        /** How long a tap lasts where the phone has no tap of its own, and on a controller's slower motors. */
        private const val TAP_MILLISECONDS = 20L
        private const val CONTROLLER_TAP_MILLISECONDS = 50L

        /** From this sharpness on a tap feels like a click, below it like a dull tick. */
        private const val SHARP = 0.4f

        /** Android 13 added vibration that belongs to a game's own sound and pictures; before it, touch comes closest. */
        private val ATTRIBUTES: VibrationAttributes =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                VibrationAttributes.createForUsage(VibrationAttributes.USAGE_MEDIA)
            } else {
                VibrationAttributes.Builder().setUsage(VibrationAttributes.USAGE_TOUCH).build()
            }
    }

    private val phone = context.getSystemService(VibratorManager::class.java)

    /** Asking the phone to vibrate can take a moment; the game does not wait for it. */
    private val worker = Executors.newSingleThreadExecutor()

    /** The controllers that were made to vibrate; only the worker uses it. */
    private val controllersFelt = mutableSetOf<Int>()

    /** Off while the game is not on screen. */
    @Volatile private var allowed = false

    val phoneVibrates: Boolean
        get() = phone.defaultVibrator.hasVibrator()

    /** Lets the game be felt, or stops everything. */
    fun allow(allow: Boolean) {
        allowed = allow
        if (!allow && !worker.isShutdown) worker.execute(::quiet)
    }

    /** The game's screen closes for good: everything stops, and nothing more is felt. */
    fun close() {
        allow(false)
        worker.shutdown()
    }

    private fun quiet() {
        phone.cancel()
        controllersFelt.forEach { InputDevice.getDevice(it)?.vibratorManager?.cancel() }
        controllersFelt.clear()
    }

    /** What `device` does from now on: a tap (0: none), then a buzz (0: none) for some milliseconds. */
    fun feel(
        device: Int,
        tap: Float,
        tapSharpness: Float,
        buzz: Float,
        milliseconds: Int,
    ) {
        if (!allowed) return
        // The screen may close at this very moment, and then nothing is felt.
        runCatching { worker.execute { replace(device, tap, tapSharpness, buzz, milliseconds) } }
    }

    private fun replace(
        device: Int,
        tap: Float,
        tapSharpness: Float,
        buzz: Float,
        milliseconds: Int,
    ) {
        val manager = if (device == PHONE) phone else InputDevice.getDevice(device)?.vibratorManager
        if (manager == null || manager.vibratorIds.isEmpty()) return
        val vibrator = manager.getVibrator(manager.vibratorIds.first())
        val effect = effect(vibrator, device == PHONE, tap, tapSharpness, buzz, milliseconds.toLong())
        if (effect == null || !allowed) {
            manager.cancel()
        } else {
            if (device != PHONE) controllersFelt.add(device)
            manager.vibrate(CombinedVibration.createParallel(effect), ATTRIBUTES)
        }
    }

    private fun effect(
        vibrator: Vibrator,
        isPhone: Boolean,
        tap: Float,
        tapSharpness: Float,
        buzz: Float,
        milliseconds: Long,
    ): VibrationEffect? {
        val hasBuzz = buzz > 0f && milliseconds > 0
        val tapLength = if (isPhone) TAP_MILLISECONDS else CONTROLLER_TAP_MILLISECONDS
        return when {
            tap > 0f && hasBuzz -> {
                val lengths = longArrayOf(tapLength, milliseconds)
                VibrationEffect.createWaveform(lengths, intArrayOf(strength(tap), strength(buzz)), -1)
            }

            tap > 0f -> {
                ownTap(vibrator, tap, tapSharpness) ?: VibrationEffect.createOneShot(tapLength, strength(tap))
            }

            hasBuzz -> {
                VibrationEffect.createOneShot(milliseconds, strength(buzz))
            }

            else -> {
                null
            }
        }
    }

    /** The phone maker's own click or tick, or null where there is none. */
    private fun ownTap(
        vibrator: Vibrator,
        tap: Float,
        sharpness: Float,
    ): VibrationEffect? {
        val kind =
            if (sharpness >= SHARP) {
                VibrationEffect.Composition.PRIMITIVE_CLICK
            } else {
                VibrationEffect.Composition.PRIMITIVE_LOW_TICK
            }
        if (!vibrator.areAllPrimitivesSupported(kind)) return null
        return VibrationEffect.startComposition().addPrimitive(kind, tap.coerceIn(0f, 1f)).compose()
    }

    /** Android counts strength from 1 to 255. */
    private fun strength(part: Float) = (part * STRONGEST).roundToInt().coerceIn(1, STRONGEST)
}
