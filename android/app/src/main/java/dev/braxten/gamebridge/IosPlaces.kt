// Which process each running iPhone game is in: a few "places", so that several apps run side by side.
//
// Used by OpenIphoneGame.kt (it chooses a place), IosGameActivity.kt (it claims, keeps and leaves one),
// IosPlaceNews.kt (messages to a place), and whatever must reach a game in another process (notifications, links,
// widgets, backups). Uses IosSharedStore.kt, Android's ActivityManager and the classes declared per place in
// AndroidManifest.xml.
//
// Main parts: what is written about a place, the places' processes and classes, choosing a place, claiming and
// leaving one, finding who runs, and ending games.

package dev.braxten.gamebridge

import android.app.ActivityManager
import android.app.Application
import android.content.Context
import android.content.Intent
import org.json.JSONObject
import java.io.File

/** The game running in a place, as it wrote itself down. */
internal class IosPlace(
    val number: Int,
    val app: String,
    val gameId: String,
    val pid: Int,
    /** When it was last brought to the front. */
    val used: Long,
)

/** A game on its way to a place, which its process has not claimed yet. */
private class Waiting(
    val app: String,
    val since: Long,
)

/** What is written down about one place. */
private class Slot(
    val running: IosPlace?,
    val waiting: Waiting?,
)

/**
 * The process places of iPhone apps: ":ios" and ":ios1" to ":ios3".
 *
 * A game keeps its place while it runs, so opening it again goes back to it. The table is a small file every
 * process reads; what runs right now is asked of Android, so a place left by a killed process is free again. A
 * place holds who runs there and, apart from that, at most one game waiting to start there.
 */
internal object IosPlaces {
    const val COUNT = 4

    /** The processes beside the places: an app extension's screen, and the widgets' drawing. */
    const val EXTENSION = ":iosext"
    const val WIDGETS = ":ioswidget"
    private const val FILE = "ios-places.json"

    /** How long a chosen place waits for its game to claim it. */
    private const val LAUNCH_GRACE = 30_000L
    private const val RUNNING = "running"
    private const val WAITING = "waiting"

    fun suffix(place: Int) = if (place == 0) ":ios" else ":ios$place"

    fun processName(
        context: Context,
        place: Int,
    ) = context.packageName + suffix(place)

    fun activityClass(place: Int): Class<out IosGameActivity> =
        when (place) {
            1 -> IosGameActivity1::class.java
            2 -> IosGameActivity2::class.java
            3 -> IosGameActivity3::class.java
            else -> IosGameActivity::class.java
        }

    fun newsClass(place: Int): Class<out IosPlaceNews> =
        when (place) {
            1 -> IosPlaceNews1::class.java
            2 -> IosPlaceNews2::class.java
            3 -> IosPlaceNews3::class.java
            else -> IosPlaceNews::class.java
        }

    /** The place this process is, or null in Game Bridge's own process. */
    fun here(): Int? {
        val name = Application.getProcessName() ?: return null
        val suffix = ':' + name.substringAfter(':', "")
        return (0 until COUNT).firstOrNull { suffix(it) == suffix }
    }

    private fun store(context: Context) = IosSharedStore(File(context.filesDir, FILE))

    /** The places whose process runs now, with its pid. */
    private fun processes(context: Context): Map<Int, Int> {
        val running = context.getSystemService(ActivityManager::class.java)?.runningAppProcesses.orEmpty()
        val places = (0 until COUNT).associateBy { processName(context, it) }
        return running.mapNotNull { process -> places[process.processName]?.let { it to process.pid } }.toMap()
    }

    /** The place as written, with only what still holds: a live process, and a launch not given up on. */
    private fun slot(
        kept: JSONObject,
        number: Int,
        processes: Map<Int, Int>,
    ): Slot {
        val saved = kept.optJSONObject("$number")
        val running =
            saved?.optJSONObject(RUNNING)?.let {
                IosPlace(number, it.optString("app"), it.optString("id"), it.optInt("pid"), it.optLong("used"))
            }
        val waiting = saved?.optJSONObject(WAITING)?.let { Waiting(it.optString("app"), it.optLong("since")) }
        return Slot(
            running?.takeIf { processes[number] == it.pid },
            waiting?.takeIf { System.currentTimeMillis() - it.since in 0 until LAUNCH_GRACE },
        )
    }

    private fun part(
        kept: JSONObject,
        number: Int,
    ): JSONObject = kept.optJSONObject("$number") ?: JSONObject().also { kept.put("$number", it) }

    private fun running(place: IosPlace): JSONObject =
        JSONObject()
            .put("app", place.app)
            .put("id", place.gameId)
            .put("pid", place.pid)
            .put("used", place.used)

    /**
     * The place for `app`, reserved for it; null when every place has a game on its way, so it has to wait.
     *
     * It is the one the app is in or on its way to, else a free one, else that of the game unused the longest,
     * which then ends politely before this one starts. When memory is short a running game makes way even though a
     * place is free. A place another game is on its way to is never taken.
     */
    fun choose(
        context: Context,
        app: String,
    ): Int? {
        val processes = processes(context)
        val memory = ActivityManager.MemoryInfo()
        context.getSystemService(ActivityManager::class.java)?.getMemoryInfo(memory)
        return store(context).change { kept ->
            val slots = (0 until COUNT).map { slot(kept, it, processes) }

            fun first(matches: (Slot) -> Boolean) = slots.indices.firstOrNull { matches(slots[it]) }

            val mine = first { it.waiting?.app == app } ?: first { it.waiting == null && it.running?.app == app }
            val oldest =
                slots
                    .indices
                    .filter { slots[it].waiting == null && slots[it].running != null }
                    .minByOrNull { slots[it].running?.used ?: 0 }
            val number =
                mine
                    ?: oldest?.takeIf { memory.lowMemory }
                    ?: first { it.waiting == null && it.running == null }
                    ?: oldest
                    ?: return@change null
            part(kept, number).put(WAITING, JSONObject().put("app", app).put("since", System.currentTimeMillis()))
            number
        }
    }

    /** The game in this process starts: it takes its own reservation and no one else's. */
    fun claim(
        context: Context,
        app: String,
        gameId: String,
    ) {
        val here = here() ?: return
        store(context).change { kept ->
            // A game is in one place only.
            (0 until COUNT).filter { it != here }.forEach { other ->
                val saved = kept.optJSONObject("$other")
                if (saved?.optJSONObject(RUNNING)?.optString("app") == app) saved.remove(RUNNING)
            }
            val place = part(kept, here)
            val pid = android.os.Process.myPid()
            place.put(RUNNING, running(IosPlace(here, app, gameId, pid, System.currentTimeMillis())))
            if (place.optJSONObject(WAITING)?.optString("app") == app) place.remove(WAITING)
        }
    }

    /** The game in this process was brought to the front. */
    fun used(context: Context) {
        val here = here() ?: return
        store(context).change { kept ->
            val running = kept.optJSONObject("$here")?.optJSONObject(RUNNING)
            if (running?.optInt("pid") == android.os.Process.myPid()) running.put("used", System.currentTimeMillis())
        }
    }

    /** The game in this process has ended; one that waits for the place keeps waiting. */
    fun release(context: Context) {
        val here = here() ?: return
        store(context).change { kept ->
            val place = kept.optJSONObject("$here")
            if (place?.optJSONObject(RUNNING)?.optInt("pid") == android.os.Process.myPid()) place.remove(RUNNING)
        }
    }

    /** The games that run now. */
    fun live(context: Context): List<IosPlace> {
        val kept = store(context).read()
        val processes = processes(context)
        return (0 until COUNT).mapNotNull { slot(kept, it, processes).running }
    }

    /** The place where the game with this identifier runs, or null when it doesn't run. */
    fun holding(
        context: Context,
        gameId: String,
    ): Int? = live(context).firstOrNull { it.gameId == gameId }?.number

    /** The place, other than this one, where the game of this folder runs. */
    fun elsewhere(
        context: Context,
        app: String,
    ): Int? = live(context).firstOrNull { it.app == app && it.number != here() }?.number

    /** The pids of the processes of these suffixes that run now. */
    private fun others(
        context: Context,
        suffixes: List<String>,
    ): List<Int> {
        val running = context.getSystemService(ActivityManager::class.java)?.runningAppProcesses.orEmpty()
        val names = suffixes.map { context.packageName + it }
        return running.filter { it.processName in names }.map { it.pid }
    }

    /** Ends the process of this suffix, if it runs. */
    fun kill(
        context: Context,
        suffix: String,
    ) = end(others(context, listOf(suffix)))

    /** Whether any process that runs iPhone programs is alive. */
    fun anyAlive(context: Context): Boolean =
        processes(context).isNotEmpty() || others(context, listOf(EXTENSION, WIDGETS)).isNotEmpty()

    /** Ends every process that runs iPhone programs and waits until they are gone, as before saves are swapped. */
    fun killAll(context: Context) = end(processes(context).values + others(context, listOf(EXTENSION, WIDGETS)))

    private fun end(pids: Collection<Int>) {
        pids.forEach { android.os.Process.killProcess(it) }
        val until = System.currentTimeMillis() + 3000
        while (pids.any { File("/proc/$it").exists() } && System.currentTimeMillis() < until) Thread.sleep(50)
    }

    /** Asks the running game unused the longest, other than this one, to end politely: memory is short. */
    fun endLongestUnused(context: Context) {
        // Not from an extension: the only game may be the one waiting for it.
        val own = here() ?: return
        val victim = live(context).filter { it.number != own }.minByOrNull { it.used } ?: return
        val end = Intent(context, newsClass(victim.number)).setAction(IosPlaceNews.END)
        context.sendBroadcast(end)
    }
}
