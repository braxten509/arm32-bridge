// What is kept about iPhone widgets and live activities, in one file the app's processes share.
//
// Used by IosWidgets.kt, IosWidgetSetup.kt, IosWidgetWorker.kt, IosWidgetDrawing.kt and IosLiveActivities.kt.
// Uses IosSharedStore.kt.
//
// It holds the placed widgets, the drawing jobs that wait, each widget extension's list of widgets, and the live
// activities. A job is "widget|<id>", "list|<appex>" or "activity|<appex>|<key>".
//
// Main parts: the records, placed widgets, jobs, lists and activities.

package dev.braxten.gamebridge

import android.content.Context
import android.os.SystemClock
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** A widget on the home screen. */
internal class IosPlacedWidget(
    val id: Int,
    val app: String,
    val appex: String,
    val kind: String,
    val family: Int,
)

/** A live activity of a game. */
internal class IosActivityRecord(
    val app: String,
    val type: String,
    val identifier: String,
    val state: Int,
    val attributes: String,
    val content: String,
    /** A new one at every change, so that a picture drawn for an older one is not shown. */
    val revision: Long = 0,
) {
    val key get() = "$app $type $identifier"
}

internal object IosWidgetStore {
    private const val FILE = "ios-widgets.json"
    private const val WIDGETS = "widgets"
    private const val JOBS = "jobs"
    private const val LISTS = "lists"
    private const val ACTIVITIES = "activities"

    private fun store(context: Context) = IosSharedStore(File(context.filesDir, FILE))

    private fun JSONObject.part(name: String): JSONObject = optJSONObject(name) ?: JSONObject().also { put(name, it) }

    private fun widget(
        id: Int,
        saved: JSONObject,
    ) = IosPlacedWidget(
        id,
        saved.optString("app"),
        saved.optString("appex"),
        saved.optString("kind"),
        saved.optInt("family"),
    )

    fun placed(context: Context): List<IosPlacedWidget> {
        val all = store(context).read().optJSONObject(WIDGETS) ?: return emptyList()
        return all
            .keys()
            .asSequence()
            .mapNotNull { key -> key.toIntOrNull()?.let { widget(it, all.getJSONObject(key)) } }
            .toList()
    }

    fun place(
        context: Context,
        widget: IosPlacedWidget,
    ) = store(context).change { kept ->
        kept.part(WIDGETS).put(
            widget.id.toString(),
            JSONObject()
                .put("app", widget.app)
                .put("appex", widget.appex)
                .put("kind", widget.kind)
                .put("family", widget.family),
        )
        Unit
    }

    fun remove(
        context: Context,
        ids: IntArray,
    ) = store(context).change { kept ->
        ids.forEach { kept.part(WIDGETS).remove(it.toString()) }
    }

    fun addJobs(
        context: Context,
        jobs: List<String>,
    ) = store(context).change { kept ->
        val waiting = kept.part(JOBS)
        jobs.forEach { waiting.put(it, true) }
    }

    fun hasJobs(context: Context): Boolean = (store(context).read().optJSONObject(JOBS)?.length() ?: 0) > 0

    /** The extension a job is for, or null when the job is of something that is gone. */
    private fun extensionOf(
        kept: JSONObject,
        job: String,
    ): String? {
        val parts = job.split('|', limit = 3)
        return when (parts.firstOrNull()) {
            "widget" -> kept.part(WIDGETS).optJSONObject(parts.getOrElse(1) { "" })?.optString("appex")
            "list", "activity" -> parts.getOrNull(1)
            else -> null
        }
    }

    /** Takes the waiting jobs of one extension: one program runs in the drawing process. */
    fun takeJobs(context: Context): Pair<String, List<String>>? =
        store(context).change { kept ->
            val waiting = kept.part(JOBS)
            val jobs = waiting.keys().asSequence().toList()
            jobs.filter { extensionOf(kept, it) == null }.forEach { waiting.remove(it) }
            val extension = jobs.firstNotNullOfOrNull { extensionOf(kept, it) }
            extension?.let { chosen ->
                val mine = jobs.filter { extensionOf(kept, it) == chosen }
                mine.forEach { waiting.remove(it) }
                chosen to mine
            }
        }

    private fun stamp(appex: String) = File(appex, "Info.plist").lastModified()

    /** The widgets of an extension as its program listed them, if it has not changed since. */
    fun list(
        context: Context,
        appex: String,
    ): JSONArray? {
        val saved = store(context).read().optJSONObject(LISTS)?.optJSONObject(appex) ?: return null
        return saved.optJSONArray("list").takeIf { saved.optLong("at") == stamp(appex) }
    }

    fun keepList(
        context: Context,
        appex: String,
        list: JSONArray,
    ) = store(context).change { kept ->
        kept.part(LISTS).put(appex, JSONObject().put("at", stamp(appex)).put("list", list))
        Unit
    }

    fun activity(
        context: Context,
        key: String,
    ): IosActivityRecord? {
        val saved = store(context).read().optJSONObject(ACTIVITIES)?.optJSONObject(key) ?: return null
        return IosActivityRecord(
            saved.optString("app"),
            saved.optString("type"),
            saved.optString("id"),
            saved.optInt("state"),
            saved.optString("attributes"),
            saved.optString("content"),
            saved.optLong("revision"),
        )
    }

    /** Runs `work` only if `activity` is still as it was, and holds off every change meanwhile. */
    fun ifUnchanged(
        context: Context,
        activity: IosActivityRecord,
        work: () -> Unit,
    ) = store(context).holding { kept ->
        val saved = kept.optJSONObject(ACTIVITIES)?.optJSONObject(activity.key)
        if (saved != null && saved.optLong("revision") == activity.revision) work()
    }

    fun keepActivity(
        context: Context,
        activity: IosActivityRecord,
    ) = store(context).change { kept ->
        kept.part(ACTIVITIES).put(
            activity.key,
            JSONObject()
                .put("app", activity.app)
                .put("type", activity.type)
                .put("id", activity.identifier)
                .put("state", activity.state)
                .put("attributes", activity.attributes)
                .put("content", activity.content)
                .put("revision", SystemClock.elapsedRealtimeNanos()),
        )
        Unit
    }

    fun removeActivity(
        context: Context,
        key: String,
    ) = store(context).change { kept ->
        kept.part(ACTIVITIES).remove(key)
        Unit
    }
}
