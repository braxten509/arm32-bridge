// Recording the game's own screen for an iPhone game's ReplayKit, as the phone service "screen".
//
// Used by IosPhoneServices.kt (the game's commands). The game's side is ios/src/apple/media/screen_recording,
// which writes the film: this file only asks the player, sends the pictures and shows the finished film.
// Only Game Bridge's own window and the game's drawing surface are copied, never another app or the system's
// bars, so Android needs no permission; the player is asked as an iPhone asks.
//
// Main parts: the service and its commands, the question, the pictures, and the preview with saving and
// sharing.

package dev.braxten.gamebridge

import android.app.AlertDialog
import android.app.Dialog
import android.content.ContentValues
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.provider.MediaStore
import android.view.PixelCopy
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.VideoView
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import kotlin.math.max

internal class IosScreenRecording(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "screen"

    private var thread: HandlerThread? = null

    @Volatile private var pumping: Handler? = null

    @Volatile private var away = false
    private var dialog: Dialog? = null
    private var recordingConfig: Pair<Int, Int>? = null

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        when (command) {
            "ask" -> {
                ask(request, words[0] == "1", words[1])
            }

            "start" -> {
                val config = words[0].toInt() to words[1].toInt()
                recordingConfig = config
                start(config.first, config.second)
            }

            "stop" -> {
                recordingConfig = null
                stopPictures()
            }

            "preview" -> {
                preview(request, File(words[0]))
            }
        }
    }

    override fun pause() {
        away = true
    }

    override fun resume() {
        away = false
    }

    override fun detachForRebuild() {
        stopPictures()
        dialog?.cancel()
        dialog = null
    }

    override fun rebind() {
        recordingConfig?.let { (longest, rate) -> start(longest, rate) }
    }

    override fun stop() {
        recordingConfig = null
        stopPictures()
        dialog?.cancel()
        dialog = null
    }

    private fun ask(
        request: Long,
        microphone: Boolean,
        game: String,
    ) {
        fun answer(
            event: String,
            withMicrophone: Boolean = false,
        ) = screen.news(name, request, event, listOf(if (withMicrophone) "1" else "0"))

        val question =
            AlertDialog
                .Builder(screen.activity)
                .setTitle("Allow Screen Recording?")
                .setMessage("“$game” would like to record its own screen and sound.")
                .setNegativeButton("Don’t Allow") { _, _ -> answer("refused") }
                .setOnCancelListener { answer("refused") }
        if (microphone) {
            question.setPositiveButton("Screen & Microphone") { _, _ -> answer("allowed", true) }
            question.setNeutralButton("Screen Only") { _, _ -> answer("allowed") }
        } else {
            question.setPositiveButton("Record Screen") { _, _ -> answer("allowed") }
        }
        dialog = question.show()
    }

    // ----- Pictures -----

    private fun surface(view: View): SurfaceView? {
        if (view is SurfaceView) return view
        if (view !is ViewGroup) return null
        return (0 until view.childCount).firstNotNullOfOrNull { surface(view.getChildAt(it)) }
    }

    /** Sends `rate` pictures a second whose longer side is at most `longest`, until "stop". */
    private fun start(
        longest: Int,
        rate: Int,
    ) {
        stopPictures()
        val view = surface(screen.activity.window.decorView) ?: return
        val worker = thread ?: HandlerThread("ios-screen-recording").also { it.start() }
        thread = worker
        val handler = Handler(worker.looper)
        pumping = handler
        handler.post(Pictures(handler, view, longest, 1000L / rate))
    }

    private fun stopPictures() {
        pumping?.removeCallbacksAndMessages(null)
        pumping = null
    }

    /** Copies the game's surface and the views over it, one picture at a time. */
    private inner class Pictures(
        private val handler: Handler,
        private val view: SurfaceView,
        private val longest: Int,
        private val interval: Long,
    ) : Runnable {
        // Set by the first picture: a film's pictures keep one size.
        private var game: Bitmap? = null
        private var over: Bitmap? = null
        private var pixels = ByteArray(0)
        private var begun = 0L

        private fun next() {
            if (pumping !== handler) return
            handler.postDelayed(this, max(1L, interval - (SystemClock.uptimeMillis() - begun)))
        }

        override fun run() {
            if (pumping !== handler) return
            begun = SystemClock.uptimeMillis()
            if (away || view.width < 2 || view.height < 2 || !view.holder.surface.isValid) return next()
            val bitmap = game ?: sized().also { game = it }
            try {
                PixelCopy.request(view, bitmap, { result ->
                    if (result == PixelCopy.SUCCESS) addViews(bitmap) else next()
                }, handler)
            } catch (_: IllegalArgumentException) {
                next()
            }
        }

        private fun sized(): Bitmap {
            val scale = minOf(1f, longest.toFloat() / max(view.width, view.height))
            val width = max(2, (view.width * scale).toInt() and 1.inv())
            val height = max(2, (view.height * scale).toInt() and 1.inv())
            return Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        }

        /** The window holds what is drawn over the game, clear where the game's surface shows. */
        private fun addViews(bitmap: Bitmap) {
            val top = over ?: Bitmap.createBitmap(bitmap.width, bitmap.height, Bitmap.Config.ARGB_8888)
            over = top
            try {
                PixelCopy.request(screen.activity.window, top, { result ->
                    if (result == PixelCopy.SUCCESS) Canvas(bitmap).drawBitmap(top, 0f, 0f, null)
                    send(bitmap)
                }, handler)
            } catch (_: IllegalArgumentException) {
                send(bitmap)
            }
        }

        private fun send(bitmap: Bitmap) {
            if (pumping !== handler) return
            if (pixels.size != bitmap.byteCount) pixels = ByteArray(bitmap.byteCount)
            bitmap.copyPixelsToBuffer(ByteBuffer.wrap(pixels))
            // Returns once the game's side is done with the picture, so that none queue up.
            val size = "${bitmap.width}$BETWEEN_WORDS${bitmap.height}"
            IosServiceNatives.news(name, 0, "frame", size, pixels)
            next()
        }
    }

    // ----- Preview -----

    private fun preview(
        request: Long,
        film: File,
    ) {
        val activity = screen.activity
        var outcome = ""
        var saved: Uri? = null
        val player = VideoView(activity)
        player.setVideoPath(film.path)
        player.setOnPreparedListener {
            it.isLooping = true
            player.start()
        }
        val frame = FrameLayout(activity)
        val height = activity.resources.displayMetrics.heightPixels / 2
        frame.addView(player, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, height))
        val shown =
            AlertDialog
                .Builder(activity)
                .setTitle("Screen recording")
                .setView(frame)
                .setPositiveButton("Save", null)
                .setNeutralButton("Share", null)
                .setNegativeButton("Done", null)
                .setOnDismissListener { screen.news(name, request, "done", listOf(outcome)) }
                .show()
        // The buttons of their own keep the preview open after saving or sharing.
        shown.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
            saved = saved ?: save(film)
            if (saved != null) {
                outcome = "saved"
                shown.dismiss()
            }
        }
        shown.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener {
            saved = saved ?: save(film)
            val uri = saved ?: return@setOnClickListener
            val send = Intent(Intent.ACTION_SEND).setType("video/mp4").putExtra(Intent.EXTRA_STREAM, uri)
            send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            if (startIosActivity(activity, Intent.createChooser(send, null))) outcome = "shared"
        }
        dialog = shown
    }

    /** Puts the film into the phone's gallery, which needs no permission; null when it can't be written. */
    private fun save(film: File): Uri? {
        val values = ContentValues()
        values.put(MediaStore.MediaColumns.DISPLAY_NAME, "Recording_${System.currentTimeMillis()}.mp4")
        values.put(MediaStore.MediaColumns.MIME_TYPE, "video/mp4")
        values.put(MediaStore.MediaColumns.RELATIVE_PATH, "Movies/${screen.gameId.replace('/', '_')}")
        values.put(MediaStore.MediaColumns.IS_PENDING, 1)
        val resolver = screen.activity.contentResolver
        val library = MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        val uri = resolver.insert(library, values) ?: return null
        val written =
            try {
                resolver.openOutputStream(uri)?.use { out -> film.inputStream().use { it.copyTo(out) } } != null
            } catch (_: IOException) {
                false
            }
        if (!written) {
            resolver.delete(uri, null, null)
            return null
        }
        val done = ContentValues()
        done.put(MediaStore.MediaColumns.IS_PENDING, 0)
        resolver.update(uri, done, null, null)
        return uri
    }
}
