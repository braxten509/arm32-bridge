// Where the phone is, for an iPhone game: Android's LocationManager, compass sensors and Geocoder.
//
// Used by IosPhoneServices.kt, as the phone services "location" and "location_precise". The game's side is
// ios/src/apple/services/core_location. Uses no Google services: only Android's own.
//
// Main parts: the permission, what the game asks at once, places (updates and single fixes), the compass,
// looking up addresses, and the second service that asks for the exact place.
//
// Android grants the exact place to all of Game Bridge at once, so a game gets it only when its own player
// gave it, for good or until the game leaves the screen; otherwise what it hears is made rough here.

package dev.braxten.gamebridge

import android.Manifest
import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.hardware.GeomagneticField
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.location.Address
import android.location.Geocoder
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.location.LocationRequest
import android.os.Build
import android.os.CancellationSignal
import android.os.SystemClock
import java.io.IOException
import java.util.Locale
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.max

/** Seconds from 1970 to 2001, where Apple's clocks start. */
private const val SECONDS_TO_2001 = 978_307_200.0
private const val MILLISECONDS = 1000.0
private const val NANOSECONDS = 1_000_000_000L

/** A place known longer ago than this is not told when updates start. */
private const val FRESH_SECONDS = 600L

/** How long one fix may take. */
private const val ONCE_MILLISECONDS = 15_000L

/** How hard to look, as the game's side numbers it: 0 is not at all. */
private const val COARSE = 1
private const val BALANCED = 2
private const val PRECISE = 3
private const val PRECISE_INTERVAL = 1000L
private const val BALANCED_INTERVAL = 3000L
private const val COARSE_INTERVAL = 30_000L
private const val MOST_PLACES = 5
private const val UNKNOWN = -1.0
private const val FULL_TURN = 360f
private const val ROTATION_ACCURACY_PLACE = 4
private const val HIGH_ACCURACY_DEGREES = 10.0
private const val MEDIUM_ACCURACY_DEGREES = 25.0
private const val LOW_ACCURACY_DEGREES = 45.0

/** How rough the rough place is: a grid this many degrees of latitude wide, about two kilometres. */
private const val ROUGH_DEGREES = 0.02
private const val ROUGH_METERS = 2000.0
private const val LEAST_COSINE = 0.01

private fun granted(
    context: Context,
    permission: String,
): Boolean = context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

internal class IosLocation(
    private val screen: PhoneScreen,
) : PhoneService,
    SensorEventListener {
    override val name = "location"
    override val permissions =
        listOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)

    // "watch" looks for itself; the rest tells nothing of where the player is.
    override val open = setOf("watch", "heading", "geocode", "reverse", "on", "compass", "precise", "cancelonce")

    private val context = screen.appContext
    private val places = context.getSystemService(LocationManager::class.java)
    private val sensors = context.getSystemService(SensorManager::class.java)
    private val executor = context.mainExecutor
    private var quality = 0
    private var compassWanted = false
    private var isPaused = false

    /** The exact place was given for this time on the screen only. */
    private var isExactForNow = false
    private var lastFix: Location? = null
    private val field = FloatArray(3)
    private var fieldAccuracy = SensorManager.SENSOR_STATUS_UNRELIABLE

    private val listener = LocationListener { location -> if (mayTell()) fix(0, location) }

    /** One `requestLocation` being looked for, by the game's number for it. */
    private class Once(
        val request: Long,
        val wanted: Int,
    ) {
        var signal = CancellationSignal()
    }

    private val singles = mutableMapOf<String, Once>()

    private fun mayTell(): Boolean = !isPaused && allowed(screen) && screen.answers.allowed(name)

    private fun isExact(): Boolean =
        granted(context, Manifest.permission.ACCESS_FINE_LOCATION) &&
            (isExactForNow || screen.answers.allowed("location_precise"))

    private val switched =
        object : BroadcastReceiver() {
            override fun onReceive(
                context: Context,
                intent: Intent,
            ) {
                screen.news(name, 0, "settings")
                listen()
            }
        }

    /** The rough place alone is enough: the player may give only that. */
    override fun allowed(screen: PhoneScreen): Boolean = granted(context, Manifest.permission.ACCESS_COARSE_LOCATION)

    override fun start() {
        context.registerReceiver(
            switched,
            IntentFilter(LocationManager.MODE_CHANGED_ACTION),
            Context.RECEIVER_NOT_EXPORTED,
        )
    }

    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        val yes =
            when (command) {
                "on" -> places?.isLocationEnabled == true
                "precise" -> isExact()
                "compass" -> rotation() != null && magnet() != null
                else -> return null
            }
        return if (yes) "1" else "0"
    }

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        when (command) {
            "watch" -> {
                quality = words.firstOrNull()?.toIntOrNull() ?: 0
                listen()
            }

            "once" -> {
                val number = words.getOrElse(1) { "" }
                val single = Once(request, words.firstOrNull()?.toIntOrNull() ?: PRECISE)
                singles.put(number, single)?.let(::giveUp)
                // Asked while the screen is away: looked for when it is back.
                if (!isPaused) look(number, single)
            }

            "cancelonce" -> {
                singles.remove(words.firstOrNull())?.let(::giveUp)
            }

            "temporary" -> {
                isExactForNow = true
                screen.news(name, request, "given")
            }

            "heading" -> {
                compassWanted = words.firstOrNull() == "1"
                listenToCompass()
            }

            "geocode" -> {
                geocode(request, words)
            }

            "reverse" -> {
                reverse(request, words)
            }
        }
    }

    override fun pause() {
        isPaused = true
        isExactForNow = false
        singles.values.forEach { it.signal.cancel() }
        listen()
        listenToCompass()
    }

    override fun resume() {
        isPaused = false
        // The permission or the switch may have been changed in Android's settings.
        screen.news(name, 0, "settings")
        listen()
        listenToCompass()
        singles.toMap().forEach { (number, single) ->
            single.signal = CancellationSignal()
            look(number, single)
        }
    }

    override fun stop() {
        singles.values.forEach(::giveUp)
        singles.clear()
        quality = 0
        compassWanted = false
        listen()
        listenToCompass()
        runCatching { context.unregisterReceiver(switched) }
    }

    private fun provider(): String? {
        val manager = places ?: return null
        val fine = granted(context, Manifest.permission.ACCESS_FINE_LOCATION)
        val choices =
            listOfNotNull(
                LocationManager.FUSED_PROVIDER,
                LocationManager.GPS_PROVIDER.takeIf { fine },
                LocationManager.NETWORK_PROVIDER,
                LocationManager.GPS_PROVIDER,
            )
        return choices.firstOrNull { manager.hasProvider(it) }
    }

    private fun request(
        wanted: Int,
        duration: Long? = null,
    ): LocationRequest {
        val interval =
            when (wanted) {
                PRECISE -> PRECISE_INTERVAL
                BALANCED -> BALANCED_INTERVAL
                else -> COARSE_INTERVAL
            }
        val builder =
            LocationRequest.Builder(interval).setQuality(
                when (wanted) {
                    PRECISE -> LocationRequest.QUALITY_HIGH_ACCURACY
                    COARSE -> LocationRequest.QUALITY_LOW_POWER
                    else -> LocationRequest.QUALITY_BALANCED_POWER_ACCURACY
                },
            )
        if (duration != null) builder.setDurationMillis(duration)
        return builder.build()
    }

    @SuppressLint("MissingPermission")
    private fun listen() {
        val manager = places ?: return
        manager.removeUpdates(listener)
        if (quality == 0 || !mayTell()) return
        val provider = provider() ?: return
        try {
            manager.requestLocationUpdates(provider, request(quality), executor, listener)
            val known = manager.getLastKnownLocation(provider) ?: return
            val age = (SystemClock.elapsedRealtimeNanos() - known.elapsedRealtimeNanos) / NANOSECONDS
            if (age < FRESH_SECONDS) fix(0, known)
        } catch (_: SecurityException) {
            screen.news(name, 0, "settings")
        }
    }

    private fun giveUp(single: Once) {
        single.signal.cancel()
        screen.news(name, single.request, "cancelled")
    }

    @SuppressLint("MissingPermission")
    private fun look(
        number: String,
        single: Once,
    ) {
        val manager = places
        val provider = provider()
        val signal = single.signal
        val end = { location: Location? ->
            // Asked again right before it is told: given up, or no longer allowed, it is not.
            if (singles[number] === single && !signal.isCanceled) {
                singles.remove(number)
                if (location == null || !mayTell()) {
                    screen.news(name, single.request, "failed")
                } else {
                    fix(single.request, location)
                }
            }
        }
        if (manager == null || provider == null || !mayTell()) return end(null)
        try {
            manager.getCurrentLocation(provider, request(single.wanted, ONCE_MILLISECONDS), signal, executor, end)
        } catch (_: SecurityException) {
            end(null)
        }
    }

    private fun fix(
        request: Long,
        location: Location,
    ) {
        lastFix = location
        val ellipsoidal = if (location.hasAltitude()) location.altitude else 0.0
        var altitude = ellipsoidal
        var vertical =
            if (location.hasVerticalAccuracy()) location.verticalAccuracyMeters.toDouble() else UNKNOWN
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE && location.hasMslAltitude()) {
            altitude = location.mslAltitudeMeters
            if (location.hasMslAltitudeAccuracy()) vertical = location.mslAltitudeAccuracyMeters.toDouble()
        }
        if (!location.hasAltitude()) vertical = UNKNOWN
        val values =
            listOf(
                location.latitude,
                location.longitude,
                altitude,
                ellipsoidal,
                if (location.hasAccuracy()) location.accuracy.toDouble() else 0.0,
                vertical,
                if (location.hasBearing()) location.bearing.toDouble() else UNKNOWN,
                if (location.hasBearingAccuracy()) location.bearingAccuracyDegrees.toDouble() else UNKNOWN,
                if (location.hasSpeed()) location.speed.toDouble() else UNKNOWN,
                if (location.hasSpeedAccuracy()) location.speedAccuracyMetersPerSecond.toDouble() else UNKNOWN,
                location.time / MILLISECONDS - SECONDS_TO_2001,
                if (location.isMock) 1.0 else 0.0,
            )
        val told = if (isExact()) values else rough(values)
        screen.news(name, request, "fix", told.map(Double::toString))
    }

    /** A place's values with only the neighbourhood left in them. */
    private fun rough(values: List<Double>): List<Double> {
        val (latitude, longitude) = values
        val north = (floor(latitude / ROUGH_DEGREES) + 0.5) * ROUGH_DEGREES
        val width = ROUGH_DEGREES / max(cos(Math.toRadians(north)), LEAST_COSINE)
        val east = (floor(longitude / width) + 0.5) * width
        val time = values[values.size - 2]
        val madeUp = values.last()
        return listOf(north, east, 0.0, 0.0, max(values[4], ROUGH_METERS), UNKNOWN) +
            listOf(UNKNOWN, UNKNOWN, UNKNOWN, UNKNOWN, time, madeUp)
    }

    private fun rotation(): Sensor? = sensors?.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR)

    private fun magnet(): Sensor? = sensors?.getDefaultSensor(Sensor.TYPE_MAGNETIC_FIELD)

    private fun listenToCompass() {
        val manager = sensors ?: return
        manager.unregisterListener(this)
        if (!compassWanted || isPaused) return
        listOfNotNull(rotation(), magnet()).forEach {
            manager.registerListener(this, it, SensorManager.SENSOR_DELAY_UI)
        }
    }

    override fun onSensorChanged(event: SensorEvent) {
        if (event.sensor.type == Sensor.TYPE_MAGNETIC_FIELD) {
            event.values.copyInto(field, endIndex = field.size)
            return
        }
        val matrix = FloatArray(9)
        SensorManager.getRotationMatrixFromVector(matrix, event.values)
        val angles = FloatArray(3)
        SensorManager.getOrientation(matrix, angles)
        val magnetic = (Math.toDegrees(angles[0].toDouble()).toFloat() + FULL_TURN) % FULL_TURN
        val time = System.currentTimeMillis()
        // The true north needs to know where on Earth this is.
        val trueNorth =
            lastFix?.let {
                val earth =
                    GeomagneticField(it.latitude.toFloat(), it.longitude.toFloat(), it.altitude.toFloat(), time)
                ((magnetic + earth.declination + FULL_TURN) % FULL_TURN).toDouble()
            } ?: UNKNOWN
        val values =
            listOf(
                magnetic.toDouble(),
                trueNorth,
                headingAccuracy(event),
                field[0].toDouble(),
                field[1].toDouble(),
                field[2].toDouble(),
                time / MILLISECONDS - SECONDS_TO_2001,
            )
        screen.news(name, 0, "heading", values.map(Double::toString))
    }

    private fun headingAccuracy(event: SensorEvent): Double {
        val told = event.values.getOrNull(ROTATION_ACCURACY_PLACE)
        if (told != null && told >= 0f) return Math.toDegrees(told.toDouble())
        return when (fieldAccuracy) {
            SensorManager.SENSOR_STATUS_ACCURACY_HIGH -> HIGH_ACCURACY_DEGREES
            SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM -> MEDIUM_ACCURACY_DEGREES
            SensorManager.SENSOR_STATUS_ACCURACY_LOW -> LOW_ACCURACY_DEGREES
            else -> UNKNOWN
        }
    }

    override fun onAccuracyChanged(
        sensor: Sensor,
        accuracy: Int,
    ) {
        if (sensor.type == Sensor.TYPE_MAGNETIC_FIELD) fieldAccuracy = accuracy
    }

    private fun geocoder(tag: String): Geocoder? {
        if (!Geocoder.isPresent()) return null
        val locale = if (tag.isEmpty()) Locale.getDefault() else Locale.forLanguageTag(tag)
        return Geocoder(context, locale)
    }

    private fun answers(request: Long) =
        object : Geocoder.GeocodeListener {
            override fun onGeocode(addresses: MutableList<Address>) {
                screen.news(name, request, "places", addresses.flatMap(::wordsOf))
            }

            override fun onError(errorMessage: String?) {
                screen.news(name, request, "failed")
            }
        }

    private fun geocode(
        request: Long,
        words: List<String>,
    ) {
        val geocoder = geocoder(words.getOrElse(1) { "" })
        if (geocoder == null) {
            screen.news(name, request, "failed")
            return
        }
        try {
            geocoder.getFromLocationName(words.first(), MOST_PLACES, answers(request))
        } catch (_: IllegalArgumentException) {
            screen.news(name, request, "failed")
        } catch (_: IOException) {
            screen.news(name, request, "failed")
        }
    }

    private fun reverse(
        request: Long,
        words: List<String>,
    ) {
        val latitude = words.getOrNull(0)?.toDoubleOrNull()
        val longitude = words.getOrNull(1)?.toDoubleOrNull()
        val geocoder = geocoder(words.getOrElse(2) { "" })
        if (latitude == null || longitude == null || geocoder == null) {
            screen.news(name, request, "failed")
            return
        }
        try {
            geocoder.getFromLocation(latitude, longitude, 1, answers(request))
        } catch (_: IllegalArgumentException) {
            screen.news(name, request, "failed")
        } catch (_: IOException) {
            screen.news(name, request, "failed")
        }
    }

    /** A place's words, in the order the game's side takes them (core_location/geocoder.rs). */
    private fun wordsOf(address: Address): List<String> =
        listOf(
            address.featureName,
            address.thoroughfare,
            address.subThoroughfare,
            address.locality,
            address.subLocality,
            address.adminArea,
            address.subAdminArea,
            address.postalCode,
            address.countryCode,
            address.countryName,
            if (address.hasLatitude()) address.latitude.toString() else "0",
            if (address.hasLongitude()) address.longitude.toString() else "0",
        ).map { it.orEmpty().replace(BETWEEN_WORDS, " ") }
}

/** Asks only for the exact place, when the player first gave the rough one. */
internal class IosPreciseLocation(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "location_precise"
    override val permissions =
        listOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)

    override fun allowed(screen: PhoneScreen): Boolean =
        granted(this.screen.activity, Manifest.permission.ACCESS_FINE_LOCATION)
}
