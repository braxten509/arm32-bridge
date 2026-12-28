// The phone's camera for an iPhone game: Android's Camera2 behind the game's AVCaptureSession.
//
// Used by IosGameActivity.kt (the game's commands, Android's question, leaving) and IosPictureDrawing.kt (it draws the
// live picture among the game's pictures). The game's side is ios/src/apple/media/video_assets/capture.
//
// Uses IosCameraList.kt for what the camera can do. Main parts: IosCameraNews, command, running, focus, photos,
// drawing, leaving.

package dev.braxten.gamebridge

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.Rect
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CameraMetadata
import android.hardware.camera2.CaptureFailure
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.CaptureResult
import android.hardware.camera2.TotalCaptureResult
import android.hardware.camera2.params.MeteringRectangle
import android.hardware.camera2.params.OutputConfiguration
import android.hardware.camera2.params.SessionConfiguration
import android.media.Image
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Size
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.view.ViewGroup
import java.io.ByteArrayOutputStream
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/** What the game hears of the camera (ios/src/loader/android_camera.rs); `session` is the game's number. */
internal class IosCameraNews(
    val answer: (allowed: Boolean) -> Unit,
    val frame: (session: Long, time: Long, picture: Image) -> Unit,
    val photo: (number: Long, jpeg: ByteArray?) -> Unit,
    val failed: (session: Long, problem: String) -> Unit,
    val away: (session: Long, away: Boolean) -> Unit,
    val exposure: (session: Long, seconds: Double, sensitivity: Int, aperture: Float) -> Unit,
)

/**
 * One running camera at a time, as a game's session has it.
 *
 * Commands, drawing and Camera2's own news come on the screen's thread; pictures come on a thread of the
 * camera's.
 *
 * The live picture is a TextureView, a child of the view that draws the game's pictures
 * (`parent`), which draws it wherever the picture list has "camera:".
 */
internal class IosCamera(
    private val activity: Activity,
    private val parent: ViewGroup,
    private val news: IosCameraNews,
    private var isAway: Boolean,
) {
    companion object {
        const val PATH = "camera:"
        const val REQUEST = 7311
        private const val JPEG_QUALITY = 95
        private const val PICTURES = 2
        private const val NANOSECONDS = 1e9

        /** The exposure is told anew once it has changed by this share. */
        private const val EXPOSURE_STEP = 0.08

        /** Half the side of the square around a tapped point, as a share of the picture. */
        private const val FOCUS_REACH = 0.05f
    }

    /** What the game's session wants of the camera (session.rs `run_camera`); a photo of no size: none. */
    private data class Wanted(
        val session: Long,
        val camera: String,
        val size: Size,
        val frames: Int,
        val takesPictures: Boolean,
        val photo: Size,
    )

    private val manager = activity.getSystemService(CameraManager::class.java)
    private val worker = HandlerThread("ios-camera").apply { start() }
    private val pictureThread = Handler(worker.looper)
    private var wanted: Wanted? = null

    private var opening: Wanted? = null
    private var device: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var facts: CameraCharacteristics? = null
    private var pictures: ImageReader? = null
    private var photos: ImageReader? = null

    private var zoom = 1f
    private var light = false
    private var focus: MeteringRectangle? = null

    /** Readers of the set-up before, which the camera may still use. */
    private val retired = mutableListOf<ImageReader>()

    /** Counts the set-ups, so that news of an earlier one is known. */
    private var setUps = 0

    /** Whether the camera is to be set up anew once no photo is on its way. */
    private var isStale = false

    /** A photo the game asked for; `time` is known once the camera begins with it. */
    private class Photo(
        val number: Long,
        val flash: Int,
    ) {
        var time: Long? = null
    }

    /** The photos that wait for the camera to be ready, and those on their way. */
    private val asked = ArrayDeque<Photo>()
    private val owed = mutableListOf<Photo>()

    /** Files that came before the camera said which photo they are, by the time they were taken. */
    private val early = mutableMapOf<Long, ByteArray?>()

    fun command(
        name: String,
        words: List<String>,
    ) {
        when (name) {
            "access" -> activity.requestPermissions(arrayOf(Manifest.permission.CAMERA), REQUEST)
            "run" -> run(read(words))
            "stop" -> if (wanted?.session == words[0].toLong()) stop()
            "zoom" -> changed { zoom = words[0].toFloat() }
            "light" -> changed { light = words[0] == "1" }
            "focus" -> focusAt(words[0].toFloat(), words[1].toFloat())
            "photo" -> takePhoto(words[0].toLong(), words[1].toLong(), words[2].toInt())
        }
    }

    private fun read(words: List<String>) =
        Wanted(
            words[0].toLong(),
            words[1],
            Size(words[2].toInt(), words[3].toInt()),
            words[4].toInt(),
            words[5] == "1",
            Size(words[6].toInt(), words[7].toInt()),
        )

    // ----- Running -----

    private fun run(new: Wanted) {
        val old = wanted
        if (new == old) return
        wanted = new
        if (old?.camera != new.camera || old.session != new.session) {
            zoom = 1f
            light = false
            focus = null
            shut()
        }
        if (!isAway) begin()
    }

    private fun stop() {
        wanted = null
        shut()
    }

    /** Lets the camera go; photos that were on their way don't come any more. */
    private fun shut() {
        opening = null
        session = null
        isStale = false
        setUps++
        device?.close()
        device = null
        retireReaders()
        closeRetired()
        early.clear()
        val gone = asked + owed
        asked.clear()
        owed.clear()
        gone.forEach { news.photo(it.number, null) }
    }

    private fun retireReaders() {
        retired += listOfNotNull(pictures, photos)
        pictures = null
        photos = null
    }

    private fun closeRetired() {
        // On the thread that reads them, so that no picture is closed while it is read.
        val old = retired.toList()
        retired.clear()
        pictureThread.post { old.forEach { it.close() } }
    }

    private fun lost(
        of: Wanted,
        problem: String,
    ) {
        if (wanted?.session != of.session || wanted?.camera != of.camera) return
        stop()
        news.failed(of.session, problem)
    }

    /** Opens the camera, or sets the open one up anew. */
    @SuppressLint("MissingPermission")
    private fun begin() {
        val now = wanted ?: return
        if (device != null) return connect(now)
        if (opening?.camera == now.camera || !IosCameraList.allowed(activity)) return
        opening = now
        val listener =
            object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    if (opening !== now) return camera.close()
                    opening = null
                    device = camera
                    facts = manager.getCameraCharacteristics(camera.id)
                    wanted?.let(::connect)
                }

                override fun onDisconnected(camera: CameraDevice) = end(camera, "Another app took the camera")

                override fun onError(
                    camera: CameraDevice,
                    error: Int,
                ) = end(camera, "Camera error $error")

                private fun end(
                    camera: CameraDevice,
                    problem: String,
                ) {
                    val isOurs = opening === now || device === camera
                    camera.close()
                    if (isOurs) lost(now, problem)
                }
            }
        runCatching { manager.openCamera(now.camera, activity.mainExecutor, listener) }
            .onFailure { lost(now, it.toString()) }
    }

    /** Joins the camera with the live picture, the game's pictures and the photos, once no photo is on its way. */
    private fun connect(now: Wanted) {
        val camera = device ?: return
        isStale = owed.isNotEmpty()
        if (isStale) return
        retireReaders()
        early.clear()
        val setUp = ++setUps
        val listener =
            object : CameraCaptureSession.StateCallback() {
                override fun onConfigured(made: CameraCaptureSession) {
                    if (setUps != setUp) return
                    closeRetired()
                    session = made
                    repeat()
                    takeAsked()
                }

                override fun onConfigureFailed(made: CameraCaptureSession) {
                    if (setUps == setUp) lost(now, "The camera can't be set up")
                }
            }
        pictures = if (now.takesPictures) pictureReader(now) else null
        photos = if (now.photo.width > 0) photoReader(now) else null
        val before = session
        session = null
        val outputs = listOfNotNull(liveSurface(now), pictures?.surface, photos?.surface)
        // The live picture's place may still be on its way; it sets the camera up when it is there.
        if (outputs.isEmpty()) {
            before?.close()
            return closeRetired()
        }
        val wish =
            SessionConfiguration(
                SessionConfiguration.SESSION_REGULAR,
                outputs.map { OutputConfiguration(it) },
                activity.mainExecutor,
                listener,
            )
        runCatching { camera.createCaptureSession(wish) }.onFailure { lost(now, it.toString()) }
    }

    private fun pictureReader(now: Wanted) =
        ImageReader.newInstance(now.size.width, now.size.height, ImageFormat.YUV_420_888, PICTURES).apply {
            val shift = clockShift(now.camera)
            setOnImageAvailableListener({ reader ->
                runCatching { reader.acquireLatestImage() }.getOrNull()?.use {
                    news.frame(now.session, it.timestamp - shift, it)
                }
            }, pictureThread)
        }

    /** How far the clock of a camera's pictures is ahead of the game's, which stops while the phone sleeps. */
    private fun clockShift(camera: String): Long {
        val source = manager.getCameraCharacteristics(camera)[CameraCharacteristics.SENSOR_INFO_TIMESTAMP_SOURCE]
        val withSleep = source == CameraMetadata.SENSOR_INFO_TIMESTAMP_SOURCE_REALTIME
        return if (withSleep) SystemClock.elapsedRealtimeNanos() - System.nanoTime() else 0
    }

    /** Has the camera go on with the settings as they are now. */
    private fun repeat() {
        val camera = device ?: return
        val now = wanted ?: return
        val running = session ?: return
        val targets = listOfNotNull(liveSurface(now), pictures?.surface)
        if (targets.isEmpty()) return
        runCatching {
            val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
            targets.forEach(request::addTarget)
            facts?.let { IosCameraList.frames(it, now.frames) }?.let {
                request.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, it)
            }
            settle(request)
            if (light) request.set(CaptureRequest.FLASH_MODE, CameraMetadata.FLASH_MODE_TORCH)
            running.setRepeatingRequest(request.build(), hearExposure(now.session), Handler(activity.mainLooper))
        }.onFailure { android.util.Log.w("GameBridge", "camera: $it") }
    }

    /** Tells the game how the pictures are exposed, whenever that changes enough to matter (ARKit's light). */
    private fun hearExposure(session: Long) =
        object : CameraCaptureSession.CaptureCallback() {
            private var told = 0.0

            override fun onCaptureCompleted(
                captured: CameraCaptureSession,
                request: CaptureRequest,
                result: TotalCaptureResult,
            ) {
                val time = result[CaptureResult.SENSOR_EXPOSURE_TIME] ?: return
                val sensitivity = result[CaptureResult.SENSOR_SENSITIVITY] ?: return
                val gathered = time.toDouble() * sensitivity
                if (abs(gathered - told) <= told * EXPOSURE_STEP) return
                told = gathered
                val aperture = result[CaptureResult.LENS_APERTURE] ?: 0f
                news.exposure(session, time / NANOSECONDS, sensitivity, aperture)
            }
        }

    /** Zoom and focus, which photos have too. */
    private fun settle(request: CaptureRequest.Builder) {
        request.set(CaptureRequest.CONTROL_ZOOM_RATIO, zoom)
        val area = focus
        val mode =
            if (area == null) {
                CameraMetadata.CONTROL_AF_MODE_CONTINUOUS_PICTURE
            } else {
                CameraMetadata.CONTROL_AF_MODE_AUTO
            }
        if (facts?.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES)?.contains(mode) == true) {
            request.set(CaptureRequest.CONTROL_AF_MODE, mode)
        }
        if (area != null) {
            request.set(CaptureRequest.CONTROL_AF_REGIONS, arrayOf(area))
            request.set(CaptureRequest.CONTROL_AE_REGIONS, arrayOf(area))
        }
    }

    private fun changed(change: () -> Unit) {
        change()
        repeat()
    }

    // ----- Focus -----

    /** How far the phone's own picture is turned against what an iPhone's camera gives. */
    private fun turned() = Math.floorMod((facts?.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90) - 90, 360)

    /** Focuses on a point of the picture as an iPhone's camera lies, 0 to 1 each way. */
    private fun focusAt(
        x: Float,
        y: Float,
    ) {
        val most = facts?.get(CameraCharacteristics.CONTROL_MAX_REGIONS_AF) ?: 0
        val whole = facts?.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE)
        val camera = device
        val running = session
        val target = wanted?.let(::liveSurface) ?: pictures?.surface
        if (most == 0 || whole == null || camera == null || running == null || target == null) return
        val (across, down) =
            when (turned()) {
                90 -> y to 1 - x
                180 -> 1 - x to 1 - y
                270 -> 1 - y to x
                else -> x to y
            }
        val reach = (whole.width() * FOCUS_REACH).toInt()
        val left = (across * whole.width()).toInt() - reach
        val top = (down * whole.height()).toInt() - reach
        val area = Rect(left, top, left + 2 * reach, top + 2 * reach)
        if (!area.intersect(0, 0, whole.width(), whole.height())) return
        focus = MeteringRectangle(area, MeteringRectangle.METERING_WEIGHT_MAX)
        repeat()
        runCatching {
            val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
            request.addTarget(target)
            settle(request)
            request.set(CaptureRequest.CONTROL_AF_TRIGGER, CameraMetadata.CONTROL_AF_TRIGGER_START)
            running.capture(request.build(), null, null)
        }
    }

    // ----- Photos -----

    private fun photoReader(now: Wanted) =
        ImageReader.newInstance(now.photo.width, now.photo.height, ImageFormat.JPEG, PICTURES).apply {
            val turn = turned()
            setOnImageAvailableListener({ reader ->
                runCatching {
                    reader.acquireNextImage().use { image ->
                        val bytes = image.planes[0].buffer
                        image.timestamp to ByteArray(bytes.remaining()).also { bytes.get(it) }
                    }
                }.onSuccess { (time, jpeg) ->
                    val lying = if (turn == 0) jpeg else turn(jpeg, turn)
                    parent.post { if (photos === this) arrived(time, lying) }
                }
            }, pictureThread)
        }

    /** The photo as an iPhone's camera would lie, clockwise by `degrees`. */
    private fun turn(
        jpeg: ByteArray,
        degrees: Int,
    ): ByteArray? {
        val photo = BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size) ?: return null
        val matrix = Matrix().apply { setRotate(degrees.toFloat()) }
        val turned = Bitmap.createBitmap(photo, 0, 0, photo.width, photo.height, matrix, false)
        val out = ByteArrayOutputStream()
        turned.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, out)
        return out.toByteArray()
    }

    /** The file of the photo taken at `time`. */
    private fun arrived(
        time: Long,
        jpeg: ByteArray?,
    ) {
        val photo = owed.find { it.time == time }
        if (photo == null) early[time] = jpeg else over(photo, jpeg)
    }

    /** Gives the game a photo, or tells it that there is none. */
    private fun over(
        photo: Photo,
        jpeg: ByteArray?,
    ) {
        if (!owed.remove(photo)) return
        news.photo(photo.number, jpeg)
        if (owed.isEmpty() && isStale) wanted?.let(::connect)
    }

    /** `flash` is an AVCaptureFlashMode: off, on or automatic. */
    private fun takePhoto(
        of: Long,
        number: Long,
        flash: Int,
    ) {
        val now = wanted
        val comes = now?.session == of && now.photo.width > 0 && !isAway && IosCameraList.allowed(activity)
        if (!comes) return news.photo(number, null)
        asked.addLast(Photo(number, flash))
        takeAsked()
    }

    /** Takes the photos that waited for the camera; one that is being set up takes them when it is ready. */
    private fun takeAsked() {
        val camera = device ?: return
        while (!isStale && asked.isNotEmpty()) {
            val running = session ?: return
            val target = photos?.surface ?: return
            val photo = asked.removeFirst()
            owed += photo
            runCatching {
                running.capture(photoRequest(camera, target, photo.flash), watch(photo), Handler(activity.mainLooper))
            }.onFailure { over(photo, null) }
        }
    }

    /** Hears what becomes of a photo. */
    private fun watch(photo: Photo) =
        object : CameraCaptureSession.CaptureCallback() {
            override fun onCaptureStarted(
                session: CameraCaptureSession,
                request: CaptureRequest,
                timestamp: Long,
                frameNumber: Long,
            ) {
                photo.time = timestamp
                if (timestamp in early) over(photo, early.remove(timestamp))
            }

            override fun onCaptureFailed(
                session: CameraCaptureSession,
                request: CaptureRequest,
                failure: CaptureFailure,
            ) {
                // Else the file still comes, or is said to be lost.
                if (!failure.wasImageCaptured()) over(photo, null)
            }

            override fun onCaptureBufferLost(
                session: CameraCaptureSession,
                request: CaptureRequest,
                target: Surface,
                frameNumber: Long,
            ) = over(photo, null)

            override fun onCaptureSequenceAborted(
                session: CameraCaptureSession,
                sequenceId: Int,
            ) = over(photo, null)
        }

    private fun photoRequest(
        camera: CameraDevice,
        target: Surface,
        flash: Int,
    ): CaptureRequest {
        val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE)
        request.addTarget(target)
        settle(request)
        request.set(CaptureRequest.JPEG_ORIENTATION, 0)
        request.set(CaptureRequest.JPEG_QUALITY, JPEG_QUALITY.toByte())
        when {
            light -> {
                request.set(CaptureRequest.FLASH_MODE, CameraMetadata.FLASH_MODE_TORCH)
            }

            flash == 1 -> {
                request.set(CaptureRequest.CONTROL_AE_MODE, CameraMetadata.CONTROL_AE_MODE_ON_ALWAYS_FLASH)
            }

            flash == 2 -> {
                request.set(CaptureRequest.CONTROL_AE_MODE, CameraMetadata.CONTROL_AE_MODE_ON_AUTO_FLASH)
            }
        }
        return request.build()
    }

    // ----- The live picture -----

    /** The live picture's view, once a layer of the game shows one. */
    private var live: TextureView? = null
    private var liveOutput: Surface? = null
    private val place = Matrix()

    /** Where the camera draws the live picture, in the size the session has. */
    private fun liveSurface(now: Wanted): Surface? {
        val texture = live?.surfaceTexture ?: return null
        texture.setDefaultBufferSize(now.size.width, now.size.height)
        return liveOutput ?: Surface(texture).also { liveOutput = it }
    }

    private fun liveView(): TextureView {
        live?.let { return it }
        val view = TextureView(activity)
        view.surfaceTextureListener =
            object : TextureView.SurfaceTextureListener {
                override fun onSurfaceTextureAvailable(
                    texture: SurfaceTexture,
                    width: Int,
                    height: Int,
                ) {
                    if (!isAway) begin()
                }

                override fun onSurfaceTextureSizeChanged(
                    texture: SurfaceTexture,
                    width: Int,
                    height: Int,
                ) = Unit

                override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
                    liveOutput?.release()
                    liveOutput = null
                    return true
                }

                override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit
            }
        live = view
        // Not while the parent draws.
        parent.post { parent.addView(view) }
        return view
    }

    /**
     * Draws the live picture over `wide` x `high` points, by `child` (the parent's drawChild).
     *
     * `path` is "camera:", the session, how it fills the layer, its angle and whether it is mirrored
     * (preview.rs `show`). The view itself always holds the picture upright for a phone held upright, a front
     * camera's mirrored; the canvas does the rest.
     */
    fun draw(
        canvas: Canvas,
        path: String,
        wide: Float,
        high: Float,
        child: (Canvas, View) -> Unit,
    ) {
        val (number, fill, angle, mirrored) = path.removePrefix(PATH).split(':')
        val now = wanted ?: return
        if (now.session != number.toLong()) return
        val view = liveView()
        val sensor = facts?.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
        val isFront = facts?.get(CameraCharacteristics.LENS_FACING) == CameraMetadata.LENS_FACING_FRONT
        val isUpright = sensor % 180 == 0
        val width = if (isUpright) now.size.width else now.size.height
        val height = if (isUpright) now.size.height else now.size.width
        if (view.width != width || view.height != height) return lay(view, width, height)
        val turn = angle.toInt() - 90
        val isAcross = turn % 180 != 0
        val across = wide / if (isAcross) height else width
        val down = high / if (isAcross) width else height
        val (scaleX, scaleY) =
            when (fill) {
                "stretch" -> across to down
                "fill" -> max(across, down).let { it to it }
                else -> min(across, down).let { it to it }
            }
        place.setTranslate(-width / 2f, -height / 2f)
        if (isFront) place.postScale(-1f, 1f)
        place.postRotate(turn.toFloat())
        if (mirrored == "1") place.postScale(-1f, 1f)
        place.postScale(scaleX, scaleY)
        place.postTranslate(wide / 2, high / 2)
        canvas.save()
        canvas.clipRect(0f, 0f, wide, high)
        canvas.concat(place)
        canvas.translate(-view.x, -view.y)
        child(canvas, view)
        canvas.restore()
    }

    private fun lay(
        view: View,
        width: Int,
        height: Int,
    ) {
        parent.post {
            view.measure(
                View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY),
            )
            view.layout(0, 0, width, height)
            parent.invalidate()
        }
    }

    // ----- Android's question, leaving and coming back -----

    /** Takes the answer to Android's question if it is the camera's. */
    fun answered(request: Int): Boolean {
        if (request != REQUEST) return false
        news.answer(IosCameraList.allowed(activity))
        return true
    }

    fun leave() {
        isAway = true
        val now = wanted ?: return
        shut()
        news.away(now.session, true)
    }

    fun comeBack() {
        if (!isAway) return
        isAway = false
        val now = wanted ?: return
        begin()
        news.away(now.session, false)
    }

    fun close() {
        stop()
        live?.let(parent::removeView)
        worker.quitSafely()
    }
}
