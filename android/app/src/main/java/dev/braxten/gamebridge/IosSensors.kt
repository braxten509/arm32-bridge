// Hardware motion sensors (accelerometer, gyroscope, magnetometer, and rotation vector) for an iPhone game.
// Used by IosGameActivity.kt. Uses Android's SensorManager and converts readings to Apple's coordinate axes and units.
// Main parts: unit constants, availability flags, lifecycle start/stop, and SensorEventListener callbacks.

package dev.braxten.gamebridge

import android.content.Context
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.os.SystemClock

/**
 * Listens to Android's motion sensors while a game is on screen and forwards samples in Apple's units.
 *
 * Android's accelerometer reports proper acceleration in m/s^2 along (+X right, +Y up, +Z out of screen),
 * whereas Apple's UIAcceleration and CMAcceleration report gravity-signed values in standard-gravity
 * units (-android / 9.80665). Gyroscope (rad/s), magnetometer (uT), and rotation-vector quaternion share
 * the same right-handed hardware axes on portrait phones; sensor timestamps are mapped onto CLOCK_MONOTONIC.
 */
class IosSensors(
    context: Context,
    private val onAccelerometer: (Double, Double, Double, Double) -> Unit,
    private val onGyroscope: (Double, Double, Double, Double) -> Unit,
    private val onMagnetometer: (Double, Double, Double, Int, Double) -> Unit,
    private val onAttitude: (Double, Double, Double, Double, Boolean, Double) -> Unit,
) : SensorEventListener {
    companion object {
        private const val STANDARD_GRAVITY = 9.80665
        private const val NANOSECONDS_PER_SECOND = 1_000_000_000.0
        private const val MIN_VECTOR_COMPONENTS = 3
        private const val QUATERNION_COMPONENTS = 4
        private const val MAGNETIC_ACCURACY_UNCALIBRATED = -1
        private const val MAGNETIC_ACCURACY_LOW = 0
        private const val MAGNETIC_ACCURACY_MEDIUM = 1
        private const val MAGNETIC_ACCURACY_HIGH = 2
    }

    private val sensorManager: SensorManager? = context.getSystemService(SensorManager::class.java)
    private val accelerometer: Sensor? = sensorManager?.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)
    private val gyroscope: Sensor? = sensorManager?.getDefaultSensor(Sensor.TYPE_GYROSCOPE)
    private val magnetometer: Sensor? = sensorManager?.getDefaultSensor(Sensor.TYPE_MAGNETIC_FIELD)
    private val magneticRotationVector: Sensor? = sensorManager?.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR)
    private val gameRotationVector: Sensor? = sensorManager?.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR)
    private val quaternion = FloatArray(QUATERNION_COMPONENTS)
    private var listening = false

    val hasAccelerometer: Boolean
        get() = accelerometer != null

    val hasGyroscope: Boolean
        get() = gyroscope != null

    val hasMagnetometer: Boolean
        get() = magnetometer != null

    val hasDeviceMotion: Boolean
        get() = accelerometer != null || magneticRotationVector != null || gameRotationVector != null

    val hasMagneticAttitude: Boolean
        get() = magneticRotationVector != null

    /** Registers sensor listeners at game rate while the game activity is visible. */
    fun start() {
        if (listening) return
        val manager = sensorManager ?: return
        val sensors =
            listOfNotNull(
                accelerometer,
                gyroscope,
                magnetometer,
                magneticRotationVector,
                gameRotationVector,
            )
        if (sensors.isEmpty()) return
        var registeredAny = false
        for (sensor in sensors) {
            if (manager.registerListener(this, sensor, SensorManager.SENSOR_DELAY_GAME)) {
                registeredAny = true
            }
        }
        listening = registeredAny
    }

    /** Unregisters all sensor listeners when the game pauses or closes. */
    fun stop() {
        if (!listening) return
        listening = false
        sensorManager?.unregisterListener(this)
    }

    override fun onSensorChanged(event: SensorEvent) {
        if (!listening || event.values.size < MIN_VECTOR_COMPONENTS) return
        val monotonicNanos = event.timestamp - SystemClock.elapsedRealtimeNanos() + System.nanoTime()
        val timestamp = monotonicNanos / NANOSECONDS_PER_SECOND
        when (event.sensor.type) {
            Sensor.TYPE_ACCELEROMETER -> {
                val x = -event.values[0].toDouble() / STANDARD_GRAVITY
                val y = -event.values[1].toDouble() / STANDARD_GRAVITY
                val z = -event.values[2].toDouble() / STANDARD_GRAVITY
                onAccelerometer(x, y, z, timestamp)
            }

            Sensor.TYPE_GYROSCOPE -> {
                onGyroscope(
                    event.values[0].toDouble(),
                    event.values[1].toDouble(),
                    event.values[2].toDouble(),
                    timestamp,
                )
            }

            Sensor.TYPE_MAGNETIC_FIELD -> {
                val accuracy =
                    when (event.accuracy) {
                        SensorManager.SENSOR_STATUS_ACCURACY_LOW -> MAGNETIC_ACCURACY_LOW
                        SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM -> MAGNETIC_ACCURACY_MEDIUM
                        SensorManager.SENSOR_STATUS_ACCURACY_HIGH -> MAGNETIC_ACCURACY_HIGH
                        else -> MAGNETIC_ACCURACY_UNCALIBRATED
                    }
                onMagnetometer(
                    event.values[0].toDouble(),
                    event.values[1].toDouble(),
                    event.values[2].toDouble(),
                    accuracy,
                    timestamp,
                )
            }

            Sensor.TYPE_ROTATION_VECTOR, Sensor.TYPE_GAME_ROTATION_VECTOR -> {
                SensorManager.getQuaternionFromVector(quaternion, event.values)
                onAttitude(
                    quaternion[1].toDouble(),
                    quaternion[2].toDouble(),
                    quaternion[3].toDouble(),
                    quaternion[0].toDouble(),
                    event.sensor.type == Sensor.TYPE_ROTATION_VECTOR,
                    timestamp,
                )
            }
        }
    }

    override fun onAccuracyChanged(
        sensor: Sensor?,
        accuracy: Int,
    ) {}
}
