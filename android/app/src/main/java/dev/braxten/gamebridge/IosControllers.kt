// Game controllers (Bluetooth or USB) for an iPhone game: who is there, and every press and stick move.
// Used by IosGameActivity.kt, which passes on Android's key and motion events. Uses Android's InputManager.
// Main parts: ControllerListener (what the game hears), start/stop/close, key and motion events, and each controller's state.

package dev.braxten.gamebridge

import android.content.Context
import android.hardware.input.InputManager
import android.os.Handler
import android.os.Looper
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import kotlin.math.abs

/** What the game hears about controllers; `device` is Android's number for one. */
interface ControllerListener {
    fun joined(
        device: InputDevice,
        vibrates: Boolean,
    )

    fun left(device: Int)

    /** `axes`: left stick, right stick, direction pad (x, y each, up is positive), left and right trigger. */
    fun moved(
        device: Int,
        axes: FloatArray,
        buttons: Int,
    )
}

/** Follows the phone's game controllers while a game is on screen. */
class IosControllers(
    context: Context,
    private val listener: ControllerListener,
) : InputManager.InputDeviceListener {
    companion object {
        private const val PAD_X = 4
        private const val PAD_Y = 5
        private const val LEFT_TRIGGER = 6
        private const val RIGHT_TRIGGER = 7
        private const val AXIS_COUNT = 8

        /** Device IDs already announced to the running game, kept across activity rebuilds. */
        private val knownPads = mutableSetOf<Int>()

        /** The buttons, in the order of their bits (phone_input.rs has the same order). */
        private val BUTTONS =
            intArrayOf(
                KeyEvent.KEYCODE_BUTTON_A,
                KeyEvent.KEYCODE_BUTTON_B,
                KeyEvent.KEYCODE_BUTTON_X,
                KeyEvent.KEYCODE_BUTTON_Y,
                KeyEvent.KEYCODE_BUTTON_L1,
                KeyEvent.KEYCODE_BUTTON_R1,
                KeyEvent.KEYCODE_BUTTON_THUMBL,
                KeyEvent.KEYCODE_BUTTON_THUMBR,
                KeyEvent.KEYCODE_BUTTON_START,
                KeyEvent.KEYCODE_BUTTON_SELECT,
                KeyEvent.KEYCODE_BUTTON_MODE,
            )
    }

    /** One controller as it stands now. */
    private class Pad(
        device: InputDevice,
    ) {
        val axes = FloatArray(AXIS_COUNT)
        var buttons = 0

        /** Direction pad keys held, for controllers that send keys and not a hat axis. */
        val padKeys = mutableSetOf<Int>()

        /** Most controllers send the right stick as Z and RZ; some old ones as RX and RY. */
        val rightStick =
            if (has(device, MotionEvent.AXIS_Z) && has(device, MotionEvent.AXIS_RZ)) {
                MotionEvent.AXIS_Z to MotionEvent.AXIS_RZ
            } else {
                MotionEvent.AXIS_RX to MotionEvent.AXIS_RY
            }

        /** The axis each trigger moves, or null when it is only a button. */
        val leftTrigger =
            listOf(MotionEvent.AXIS_LTRIGGER, MotionEvent.AXIS_BRAKE).firstOrNull { has(device, it) }
        val rightTrigger =
            listOf(MotionEvent.AXIS_RTRIGGER, MotionEvent.AXIS_GAS).firstOrNull { has(device, it) }

        private fun has(
            device: InputDevice,
            axis: Int,
        ) = device.getMotionRange(axis, InputDevice.SOURCE_JOYSTICK) != null
    }

    private val manager = context.getSystemService(InputManager::class.java)
    private val pads = mutableMapOf<Int, Pad>()
    private var listening = false

    /** Tells of the controllers that are there and listens for more. */
    fun start() {
        if (listening) return
        listening = true
        manager.registerInputDeviceListener(this, Handler(Looper.getMainLooper()))
        val there = manager.inputDeviceIds.toSet()
        (pads.keys + knownPads).filter { it !in there }.forEach(::onInputDeviceRemoved)
        there.forEach(::onInputDeviceAdded)
    }

    /** Releases every held button, trigger, direction pad, and stick while keeping listeners active. */
    fun releaseHeld() {
        for ((id, pad) in pads) {
            pad.axes.fill(0f)
            pad.buttons = 0
            pad.padKeys.clear()
            listener.moved(id, pad.axes, 0)
        }
    }

    /** The game is not on screen: everything held is let go, and nothing more is heard. */
    fun stop() {
        if (!listening) return
        listening = false
        manager.unregisterInputDeviceListener(this)
        releaseHeld()
    }

    /** The game's last screen closes: a new one tells of the controllers again. */
    fun close() {
        stop()
        (pads.keys + knownPads).toList().forEach(::onInputDeviceRemoved)
    }

    override fun onInputDeviceAdded(id: Int) {
        val device = manager.getInputDevice(id) ?: return
        if (id in pads || !isController(device)) return
        pads[id] = Pad(device)
        if (knownPads.add(id)) {
            listener.joined(device, device.vibratorManager.vibratorIds.isNotEmpty())
        }
    }

    override fun onInputDeviceRemoved(id: Int) {
        val removedPad = pads.remove(id) != null
        val removedKnown = knownPads.remove(id)
        if (removedPad || removedKnown) listener.left(id)
    }

    /** Android changed what it knows of a device, which may only now show itself as a controller. */
    override fun onInputDeviceChanged(id: Int) = onInputDeviceAdded(id)

    private fun isController(device: InputDevice) =
        !device.isVirtual &&
            (device.supportsSource(InputDevice.SOURCE_GAMEPAD) || device.supportsSource(InputDevice.SOURCE_JOYSTICK))

    /** Takes a controller's button; false for anything else, such as a keyboard or the Back key. */
    fun key(event: KeyEvent): Boolean {
        if (!listening) return false
        val pad = pads[event.deviceId] ?: return false
        val down = event.action == KeyEvent.ACTION_DOWN
        val bit = BUTTONS.indexOf(event.keyCode)
        when {
            bit >= 0 -> {
                pad.buttons = if (down) pad.buttons or (1 shl bit) else pad.buttons and (1 shl bit).inv()
            }

            event.keyCode == KeyEvent.KEYCODE_BUTTON_L2 -> {
                if (pad.leftTrigger == null) pad.axes[LEFT_TRIGGER] = if (down) 1f else 0f
            }

            event.keyCode == KeyEvent.KEYCODE_BUTTON_R2 -> {
                if (pad.rightTrigger == null) pad.axes[RIGHT_TRIGGER] = if (down) 1f else 0f
            }

            event.keyCode in KeyEvent.KEYCODE_DPAD_UP..KeyEvent.KEYCODE_DPAD_RIGHT -> {
                if (down) pad.padKeys.add(event.keyCode) else pad.padKeys.remove(event.keyCode)
                val held = { code: Int -> if (code in pad.padKeys) 1f else 0f }
                pad.axes[PAD_X] = held(KeyEvent.KEYCODE_DPAD_RIGHT) - held(KeyEvent.KEYCODE_DPAD_LEFT)
                pad.axes[PAD_Y] = held(KeyEvent.KEYCODE_DPAD_UP) - held(KeyEvent.KEYCODE_DPAD_DOWN)
            }

            else -> {
                return false
            }
        }
        if (event.repeatCount == 0) listener.moved(event.deviceId, pad.axes, pad.buttons)
        return true
    }

    /** Takes a move of a controller's sticks, triggers or direction pad; false for anything else. */
    fun motion(event: MotionEvent): Boolean {
        if (!listening) return false
        if (!event.isFromSource(InputDevice.SOURCE_JOYSTICK) || event.action != MotionEvent.ACTION_MOVE) return false
        val pad = pads[event.deviceId] ?: return false
        val axes = pad.axes
        // Android counts down as positive, an iPhone up.
        val sticks = listOf(MotionEvent.AXIS_X to MotionEvent.AXIS_Y, pad.rightStick)
        sticks.forEachIndexed { index, (across, down) ->
            axes[index * 2] = position(event, across)
            axes[index * 2 + 1] = -position(event, down)
        }
        if (pad.padKeys.isEmpty()) {
            axes[PAD_X] = event.getAxisValue(MotionEvent.AXIS_HAT_X)
            axes[PAD_Y] = -event.getAxisValue(MotionEvent.AXIS_HAT_Y)
        }
        pad.leftTrigger?.let { axes[LEFT_TRIGGER] = position(event, it) }
        pad.rightTrigger?.let { axes[RIGHT_TRIGGER] = position(event, it) }
        listener.moved(event.deviceId, axes, pad.buttons)
        return true
    }

    /** Where an axis is; the little a stick is off when nobody touches it counts as nothing. */
    private fun position(
        event: MotionEvent,
        axis: Int,
    ): Float {
        val value = event.getAxisValue(axis)
        val rest = event.device?.getMotionRange(axis, event.source)?.flat ?: 0f
        return if (abs(value) <= rest) 0f else value
    }
}
