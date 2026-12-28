// The Android widgets that show iPhone games' widgets: small, medium and large.
//
// Used by Android (declared in AndroidManifest.xml with res/xml/ios_widget_*.xml). Uses IosWidgetDrawing.kt and
// IosWidgetStore.kt. It never runs a game's code itself: the drawing process does (IosWidgetWorker.kt).
//
// Main parts: IosWidgets (the small one and what all three do), and the medium and large ones.

package dev.braxten.gamebridge

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.content.Intent
import android.os.Bundle

/** The small widget; the others differ only in size. */
open class IosWidgets : AppWidgetProvider() {
    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        if (intent.action != DUE) return super.onReceive(context, intent)
        val id = intent.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, AppWidgetManager.INVALID_APPWIDGET_ID)
        if (id != AppWidgetManager.INVALID_APPWIDGET_ID) IosWidgetDrawing.askWidgets(context, listOf(id))
    }

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray,
    ) {
        val placed = IosWidgetStore.placed(context).map { it.id }.toSet()
        IosWidgetDrawing.askWidgets(context, appWidgetIds.filter { it in placed })
    }

    override fun onAppWidgetOptionsChanged(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetId: Int,
        newOptions: Bundle,
    ) = onUpdate(context, appWidgetManager, intArrayOf(appWidgetId))

    override fun onDeleted(
        context: Context,
        appWidgetIds: IntArray,
    ) {
        IosWidgetStore.remove(context, appWidgetIds)
    }

    internal companion object {
        /** A widget's next time came. */
        const val DUE = "dev.braxten.gamebridge.WIDGET_DUE"
    }
}

/** The medium widget. */
class IosWidgetsMedium : IosWidgets()

/** The large widget. */
class IosWidgetsLarge : IosWidgets()
