// The phone's step counter, footfalls and barometer for an iPhone game's Core Motion managers.
//
// Used by IosPhoneServices.kt, as the phone service "motion". The game's side is
// ios/src/apple/services/system/motion. Uses Android's SensorManager; nothing is kept here.
//
// Main parts: what there is, commands, the listeners, and the one question of the count.

package dev.braxten.gamebridge

import android.Manifest
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings

/** Without a step for this long, walking has stopped. */
private const val STILL_AFTER = 5000L

/** A counter that never moved since the phone started tells nothing; the question is answered anyway. */
private const val NO_COUNT_AFTER = 1000L

private const val NANOSECONDS_PER_MILLISECOND = 1_000_000L

internal class IosMotion(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "motion"
    override val permissions = listOf(Manifest.permission.ACTIVITY_RECOGNITION)

    // Which sensors there are, and stopping what was started.
    override val open = setOf("has", "countstop", "detectstop", "pressurestop")

    private val handler = Handler(Looper.getMainLooper())
    private val sensors = screen.appContext.getSystemService(SensorManager::class.java)

    private fun sensor(what: String): Sensor? =
        sensors?.getDefaultSensor(
            when (what) {
                "steps" -> Sensor.TYPE_STEP_COUNTER
                "detector" -> Sensor.TYPE_STEP_DETECTOR
                else -> Sensor.TYPE_PRESSURE
            },
        )

    private val starts = Settings.Global.getInt(screen.appContext.contentResolver, Settings.Global.BOOT_COUNT, 0)

    /** The total, the clock's time and the time since the phone started when it was counted, and which start. */
    private fun countWords(event: SensorEvent): List<String> {
        val up = event.timestamp / NANOSECONDS_PER_MILLISECOND
        val time = System.currentTimeMillis() - (SystemClock.elapsedRealtime() - up)
        return listOf(event.values[0].toLong(), time, up, starts).map { it.toString() }
    }

    /** Questions of the count that wait for their sensor. */
    private val asking = mutableSetOf<SensorEventListener>()

    /** A listener that is registered at most once. */
    private inner class Listening(
        private val what: String,
        private val heard: (SensorEvent) -> Unit,
    ) : SensorEventListener {
        private var on = false

        fun start() {
            if (on) return
            val sensor = sensor(what) ?: return
            on = sensors?.registerListener(this, sensor, SensorManager.SENSOR_DELAY_NORMAL, handler) == true
        }

        fun stop() {
            if (on) sensors?.unregisterListener(this)
            on = false
        }

        override fun onSensorChanged(event: SensorEvent) = heard(event)

        override fun onAccuracyChanged(
            sensor: Sensor,
            accuracy: Int,
        ) = Unit
    }

    private val still = Runnable { screen.news(name, 0, "still") }

    private val count = Listening("steps") { screen.news(name, 0, "step", countWords(it)) }

    private val feet =
        Listening("detector") {
            screen.news(name, 0, "foot", listOf((it.timestamp / 1e9).toString()))
            handler.removeCallbacks(still)
            handler.postDelayed(still, STILL_AFTER)
        }

    private val pressure =
        Listening("pressure") {
            screen.news(name, 0, "pressure", listOf(it.values[0].toString(), (it.timestamp / 1e9).toString()))
        }

    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        if (command != "has") return null
        return if (sensor(words.firstOrNull().orEmpty()) != null) "1" else "0"
    }

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        when (command) {
            "query" -> {
                query(request)
            }

            "count" -> {
                count.start()
            }

            "countstop" -> {
                count.stop()
            }

            "detect" -> {
                feet.start()
            }

            "detectstop" -> {
                feet.stop()
                handler.removeCallbacks(still)
            }

            "pressure" -> {
                pressure.start()
            }

            "pressurestop" -> {
                pressure.stop()
            }
        }
    }

    /** Android tells the count as it is to each new listener. */
    private fun query(request: Long) {
        val manager = sensors
        val sensor = sensor("steps")
        if (manager == null || sensor == null) {
            screen.news(name, request, "none")
            return
        }
        val listener =
            object : SensorEventListener {
                override fun onSensorChanged(event: SensorEvent) {
                    asking.remove(this)
                    manager.unregisterListener(this)
                    screen.news(name, request, "count", countWords(event))
                }

                override fun onAccuracyChanged(
                    sensor: Sensor,
                    accuracy: Int,
                ) = Unit
            }
        asking.add(listener)
        manager.registerListener(listener, sensor, SensorManager.SENSOR_DELAY_NORMAL, handler)
        handler.postDelayed({
            asking.remove(listener)
            manager.unregisterListener(listener)
            screen.news(name, request, "none")
        }, NO_COUNT_AFTER)
    }

    override fun pause() {
        handler.removeCallbacks(still)
        // The app may be ended while away: what was counted is put on disk now.
        screen.news(name, 0, "paused")
    }

    override fun stop() {
        count.stop()
        feet.stop()
        pressure.stop()
        asking.forEach { sensors?.unregisterListener(it) }
        asking.clear()
        handler.removeCallbacksAndMessages(null)
    }
}
