// The list Android opens when a widget is placed: which game's widget it shows.
//
// Used by Android as the widgets' configuration screen (res/xml/ios_widget_*.xml). Exported, as Android needs, so
// it takes only a widget of our own. Uses IosApps.kt, IosWidgetStore.kt, IosWidgetDrawing.kt and IosWidgetWorker.kt
// (which lists each extension's widgets).
//
// Main parts: the screen's life, the choices, and placing the one chosen.

package dev.braxten.gamebridge

import android.app.Activity
import android.app.AlertDialog
import android.appwidget.AppWidgetManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Bundle
import android.widget.ArrayAdapter
import android.widget.Toast
import java.io.File
import kotlin.concurrent.thread

/** Asks which widget of which game to show. */
class IosWidgetSetup : Activity() {
    private var widgetId = AppWidgetManager.INVALID_APPWIDGET_ID
    private var family = IosWidgetDrawing.SMALL
    private var extensions = emptyList<Pair<IosAppFacts, IosExtensionFacts>>()
    private var choices = emptyList<IosPlacedWidget>()
    private lateinit var shown: ArrayAdapter<String>

    private val listed =
        object : BroadcastReceiver() {
            override fun onReceive(
                context: Context,
                intent: Intent,
            ) = refresh()
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setResult(RESULT_CANCELED)
        widgetId = intent.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, AppWidgetManager.INVALID_APPWIDGET_ID)
        val provider = AppWidgetManager.getInstance(this).getAppWidgetInfo(widgetId)?.provider
        if (provider == null || provider.packageName != packageName) return finish()
        family =
            listOf(IosWidgetDrawing.SMALL, IosWidgetDrawing.MEDIUM, IosWidgetDrawing.LARGE)
                .firstOrNull { IosWidgetDrawing.provider(it).name == provider.className }
                ?: return finish()
        shown = ArrayAdapter(this, android.R.layout.simple_list_item_1)
        registerReceiver(listed, IntentFilter(IosWidgetWorker.LISTED), RECEIVER_NOT_EXPORTED)
        AlertDialog
            .Builder(this)
            .setTitle("Choose a widget")
            .setAdapter(shown) { _, place -> choose(place) }
            .setOnCancelListener { finish() }
            .show()
        thread { find() }
    }

    override fun onDestroy() {
        if (::shown.isInitialized) runCatching { unregisterReceiver(listed) }
        super.onDestroy()
    }

    /** The installed games' widget extensions; those not listed yet are listed now. */
    private fun find() {
        val found =
            IosApps.installed(this).flatMap { app ->
                app.extensions.filter { it.point == IosApps.WIDGET }.map { app to it }
            }
        val unlisted = found.filter { IosWidgetStore.list(this, it.second.folder.path) == null }
        IosWidgetDrawing.ask(this, unlisted.map { "list|${it.second.folder.path}" })
        runOnUiThread {
            if (found.isEmpty()) {
                Toast.makeText(this, "No iPhone game here has widgets.", Toast.LENGTH_LONG).show()
                finish()
            } else {
                extensions = found
                refresh()
            }
        }
    }

    private fun refresh() {
        val found = mutableListOf<IosPlacedWidget>()
        val names = mutableListOf<String>()
        for ((app, extension) in extensions) {
            val appex = extension.folder.path
            val list = IosWidgetStore.list(this, appex) ?: continue
            for (index in 0 until list.length()) {
                val widget = list.optJSONObject(index) ?: continue
                val families = widget.optJSONArray("families") ?: continue
                val fits = (0 until families.length()).any { families.optInt(it) == family }
                if (widget.optString("role") != "timeline" || !fits) continue
                val kind = widget.optString("kind")
                found.add(IosPlacedWidget(widgetId, app.folder.path, appex, kind, family))
                names.add("${app.name}: ${widget.optString("name").ifEmpty { kind }}")
            }
        }
        choices = found
        shown.clear()
        shown.addAll(names)
    }

    private fun choose(place: Int) {
        val widget = choices.getOrNull(place) ?: return finish()
        if (!File(widget.appex).isDirectory) return finish()
        IosWidgetStore.place(this, widget)
        IosWidgetDrawing.show(this, widget, null, "")
        IosWidgetDrawing.askWidgets(this, listOf(widget.id))
        setResult(RESULT_OK, Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, widget.id))
        finish()
    }
}
