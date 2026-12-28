// The process that runs a widget extension, without a screen, to list and draw its widgets and live activities.
//
// Used by IosWidgetDrawing.kt, which sends it a broadcast; declared in AndroidManifest.xml with the process
// ":ioswidget". Uses IosWidgetStore.kt (the jobs), the iPhone engine (ios/src/loader/android_widgets.rs),
// GameSettings.kt and IosLiveActivities.kt.
//
// One program runs in a process, so it does the jobs of one extension and ends; further jobs start a new one.
//
// Main parts: the native calls, the broadcast, the jobs, and reading a drawn picture.

package dev.braxten.gamebridge

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.SystemClock
import org.json.JSONArray
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/** The engine's side; its library is loaded for the extension before the first call. */
internal object IosWidgetNatives {
    external fun start(
        app: String,
        home: String,
        settings: String,
    ): Boolean

    external fun list(): ByteArray?

    external fun picture(
        kind: String,
        family: Int,
        width: Double,
        height: Double,
        scale: Double,
        time: Double,
    ): ByteArray?

    external fun activity(
        type: String,
        identifier: String,
        attributes: String,
        content: String,
        stale: Boolean,
        width: Double,
        scale: Double,
    ): ByteArray?
}

/** A picture with when to draw the next one and the link of a touch. */
private class Drawn(
    val picture: Bitmap?,
    val next: Double,
    val link: String,
)

/** Draws the waiting jobs of one widget extension. */
class IosWidgetWorker : BroadcastReceiver() {
    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        if (!busy.compareAndSet(false, true)) return
        val app = context.applicationContext
        val pending = goAsync()
        thread(name = "ios-widgets") {
            runCatching { work(app) }
            if (IosWidgetStore.hasJobs(app)) later(app)
            pending.finish()
            android.os.Process.killProcess(android.os.Process.myPid())
        }
    }

    /** A further extension's jobs need a fresh process: wake again shortly after this one ends. */
    private fun later(context: Context) {
        val wake = Intent(context, IosWidgetWorker::class.java)
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val pending = PendingIntent.getBroadcast(context, 0, wake, flags)
        val at = SystemClock.elapsedRealtime() + AGAIN
        context.getSystemService(AlarmManager::class.java).set(AlarmManager.ELAPSED_REALTIME, at, pending)
    }

    private fun work(context: Context) {
        val (appex, jobs) = IosWidgetStore.takeJobs(context) ?: return
        val folder = File(appex)
        val owner = folder.parentFile?.parentFile ?: return
        if (!TrustedGames.extensionUnchanged(context, folder)) {
            // A screen that waits for the list still gets one: an empty one.
            if (jobs.any { it.startsWith("list") }) keep(context, appex, JSONArray())
            return
        }
        System.loadLibrary(Games.iphoneEngine(folder))
        val own = "ios/${owner.nameWithoutExtension}/Library/gamebridge-extensions/${folder.nameWithoutExtension}"
        val metrics = context.resources.displayMetrics
        val scale = metrics.density.toDouble().coerceIn(1.0, MOST_SCALE)
        val settings =
            GameSettings.env(context.filesDir, iosGameId(owner)) +
                ";GAME_CENTER=off;IOS_DISPLAY=${metrics.widthPixels}x${metrics.heightPixels}" +
                IosApps.proofSetting(folder)
        if (!IosWidgetNatives.start(appex, File(context.filesDir, own).path, settings)) return
        for (job in jobs) {
            val parts = job.split('|', limit = 3)
            when (parts[0]) {
                "list" -> list(context, appex)
                "widget" -> parts.getOrNull(1)?.toIntOrNull()?.let { widget(context, it, scale) }
                "activity" -> parts.getOrNull(2)?.let { activity(context, it, scale) }
            }
        }
    }

    private fun list(
        context: Context,
        appex: String,
    ) {
        val json = IosWidgetNatives.list()?.decodeToString()
        keep(context, appex, json?.let { runCatching { JSONArray(it) }.getOrNull() } ?: JSONArray())
    }

    private fun keep(
        context: Context,
        appex: String,
        list: JSONArray,
    ) {
        IosWidgetStore.keepList(context, appex, list)
        context.sendBroadcast(Intent(LISTED).setPackage(context.packageName))
    }

    private fun widget(
        context: Context,
        id: Int,
        scale: Double,
    ) {
        val widget = IosWidgetStore.placed(context).firstOrNull { it.id == id } ?: return
        val (width, height) = IosWidgetDrawing.size(widget.family)
        val now = System.currentTimeMillis() / 1000.0
        val drawn = read(IosWidgetNatives.picture(widget.kind, widget.family, width, height, scale, now)) ?: return
        // A provider that gave no picture keeps the one shown before.
        if (drawn.picture != null) IosWidgetDrawing.show(context, widget, drawn.picture, drawn.link)
        IosWidgetDrawing.again(context, widget, drawn.next)
    }

    private fun activity(
        context: Context,
        key: String,
        scale: Double,
    ) {
        val record = IosWidgetStore.activity(context, key) ?: return
        val drawn =
            read(
                IosWidgetNatives.activity(
                    record.type,
                    record.identifier,
                    record.attributes,
                    record.content,
                    record.state == IosLiveActivities.STALE,
                    ACTIVITY_WIDTH,
                    scale,
                ),
            )
        val picture = drawn?.picture ?: return
        // It may have been dismissed or changed while it was drawn.
        IosWidgetStore.ifUnchanged(context, record) { IosLiveActivities.post(context, record, picture) }
    }

    /** An answer as the engine packs it: next, the link's length and UTF-8, then the picture. */
    private fun read(bytes: ByteArray?): Drawn? {
        if (bytes == null || bytes.size < HEADER) return null
        val buffer = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        val next = buffer.double
        val length = buffer.int
        if (length < 0 || length > bytes.size - HEADER) return null
        val link = String(bytes, HEADER, length)
        val start = HEADER + length
        val picture = BitmapFactory.decodeByteArray(bytes, start, bytes.size - start)
        return Drawn(picture, next, link)
    }

    internal companion object {
        /** Told when an extension's list of widgets has been written. */
        const val LISTED = "dev.braxten.gamebridge.WIDGETS_LISTED"

        private const val HEADER = 12
        private const val AGAIN = 1_500L
        private const val MOST_SCALE = 3.0

        /** How wide an iPhone's lock screen shows a live activity, in points. */
        private const val ACTIVITY_WIDTH = 360.0

        private val busy = AtomicBoolean()
    }
}
