// Asking for widget pictures, and putting one on the home screen with its touch and its next time.
//
// Used by IosWidgets.kt, IosWidgetSetup.kt, IosWidgetWorker.kt and IosLiveActivities.kt (the "widgets" service).
// Uses IosWidgetStore.kt, OpenLinkedIphoneGame.kt (a touch), AlarmManager and res/layout/ios_widget.xml.
//
// Main parts: the sizes, asking, showing a picture, and the next time.

package dev.braxten.gamebridge

import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.view.View
import android.widget.RemoteViews
import java.io.File

internal object IosWidgetDrawing {
    /** Apple's numbers of the home screen's small, medium and large widgets. */
    const val SMALL = 0
    const val MEDIUM = 1
    const val LARGE = 2

    private val SIZES = mapOf(SMALL to (158.0 to 158.0), MEDIUM to (338.0 to 158.0), LARGE to (338.0 to 354.0))

    /** A widget's width and height in an iPhone's points, which here are Android's dp. */
    fun size(family: Int): Pair<Double, Double> = SIZES[family] ?: SIZES.getValue(SMALL)

    fun provider(family: Int): Class<out IosWidgets> =
        when (family) {
            MEDIUM -> IosWidgetsMedium::class.java
            LARGE -> IosWidgetsLarge::class.java
            else -> IosWidgets::class.java
        }

    /** Has the drawing process do these jobs. */
    fun ask(
        context: Context,
        jobs: List<String>,
    ) {
        if (jobs.isEmpty()) return
        IosWidgetStore.addJobs(context, jobs)
        context.sendBroadcast(Intent(context, IosWidgetWorker::class.java))
    }

    fun askWidgets(
        context: Context,
        ids: List<Int>,
    ) = ask(context, ids.map { "widget|$it" })

    /** The game wants its widgets of `kind`, or all of them when empty, made anew. */
    fun reload(
        context: Context,
        app: String,
        kind: String,
    ) {
        val wanted = IosWidgetStore.placed(context).filter { it.app == app && (kind.isEmpty() || it.kind == kind) }
        askWidgets(context, wanted.map { it.id })
    }

    private fun touch(
        context: Context,
        widget: IosPlacedWidget,
        link: String,
    ): PendingIntent {
        val open =
            Intent(context, OpenLinkedIphoneGame::class.java)
                .setData(Uri.fromParts("gamebridge-widget", widget.id.toString(), null))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                .putExtra("app", widget.app)
        if (link.isNotEmpty()) {
            open.putExtra(OPENED_URL, link).putExtra(OWN_LINK, true).putExtra(OPENED_FROM, widget.app)
        }
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        return PendingIntent.getActivity(context, 0, open, flags)
    }

    /** Puts `picture` on the widget; without one the game's name shows. */
    fun show(
        context: Context,
        widget: IosPlacedWidget,
        picture: Bitmap?,
        link: String,
    ) {
        val views = RemoteViews(context.packageName, R.layout.ios_widget)
        if (picture == null) {
            views.setTextViewText(R.id.ios_widget_name, iosGameName(context, File(widget.app)))
        } else {
            views.setImageViewBitmap(R.id.ios_widget_picture, picture)
            views.setViewVisibility(R.id.ios_widget_name, View.GONE)
        }
        views.setOnClickPendingIntent(android.R.id.background, touch(context, widget, link))
        AppWidgetManager.getInstance(context).updateAppWidget(widget.id, views)
    }

    /** Has the widget drawn again at `next` (seconds since 1970; below 0 never). */
    fun again(
        context: Context,
        widget: IosPlacedWidget,
        next: Double,
    ) {
        val wake =
            Intent(context, provider(widget.family))
                .setAction(IosWidgets.DUE)
                .setData(Uri.fromParts("gamebridge-widget", widget.id.toString(), null))
                .putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, widget.id)
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val pending = PendingIntent.getBroadcast(context, 0, wake, flags)
        val alarms = context.getSystemService(AlarmManager::class.java)
        if (next < 0) {
            alarms.cancel(pending)
        } else {
            alarms.set(AlarmManager.RTC, (next * 1000).toLong(), pending)
        }
    }
}
