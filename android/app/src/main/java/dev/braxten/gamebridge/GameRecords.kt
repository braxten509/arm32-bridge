// Everything Game Bridge remembers about each game, kept in one file so a move or a change happens in one place.
//
// Used by TrustedGames.kt, HiddenGames.kt, IphoneGames.kt (custom names), IphoneApps.kt (declined apps),
// OfflineAutoSwitch.kt and GameFolders.kt (moved folders). Uses Android's AtomicFile and org.json.
// Main parts: Record (one game's facts), the keys, get/update/keysWhere, moving, flags, then reading and
// writing the file. OldGamePreferences.kt fills it the first time from the six preference files it replaces.

package dev.braxten.gamebridge

import android.content.Context
import android.util.AtomicFile
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * One store for per-game facts: game-records.json in Game Bridge's private files.
 *
 * Each record has a key that says what kind of game it is about: a card's `Game.stateKey` (an
 * Android package name, `ios:<folder>` or `ipa:<file>`), `id:<bundle id>` for an iPhone game's
 * custom name, or `app:<package>` for a game's own app. A record holds only what applies to it.
 *
 * Writes are whole-file and atomic (AtomicFile), and only Game Bridge's main process writes. The
 * game screen's process only reads, and sees changes because a read reloads a file that changed.
 *
 * App-wide settings (backups, converter) stay in their own preferences; game files stay files.
 */
object GameRecords {
    private const val FILE = "game-records.json"
    private const val VERSION = 1

    /** What Game Bridge remembers about one game; defaults mean "nothing", and an empty record is dropped. */
    data class Record(
        /** An iPhone game folder's trusted program fingerprint (TrustedGames). */
        val fingerprint: String? = null,
        /** The card is under Hidden (HiddenGames). */
        val hidden: Boolean = false,
        /** An iPhone game's custom name, by its bundle id (IphoneGames). */
        val name: String? = null,
        /** The user said no to installing this game's own app (IphoneApps). */
        val appDeclined: Boolean = false,
        /** Offline Play came from Game Bridge's automatic switch (OfflineAutoSwitch). */
        val offlineAutoSwitched: Boolean = false,
        /** The user turned Record back on, so it is never switched off by itself (OfflineAutoSwitch). */
        val offlineKeepRecording: Boolean = false,
    )

    /** The file as read: records by key, moved folders (old path to new), and one-time flags. */
    private class Snapshot(
        val records: Map<String, Record>,
        val moved: Map<String, String>,
        val flags: Set<String>,
        val modified: Long,
    )

    private val lock = Any()
    private var cache: Snapshot? = null

    /** The record key of an iPhone game folder: the same as its card's `Game.stateKey`. */
    fun folderKey(folder: File) = "ios:${folder.path}"

    /** The record key of an iPhone game's bundle id, for its custom name. */
    fun idKey(id: String) = "id:$id"

    /** The record key of a game's own app (its package name), for a declined install. */
    fun appKey(packageName: String) = "app:$packageName"

    fun get(
        context: Context,
        key: String,
    ): Record = snapshot(context).records[key] ?: Record()

    /** Changes one record; a record left with nothing in it is removed. */
    fun update(
        context: Context,
        key: String,
        change: (Record) -> Record,
    ) {
        synchronized(lock) {
            val current = snapshot(context)
            val records = current.records.toMutableMap()
            put(records, key, change(records[key] ?: Record()))
            save(context, records, current.moved, current.flags)
        }
    }

    /** The keys whose records pass `test`. */
    fun keysWhere(
        context: Context,
        test: (Record) -> Boolean,
    ): Set<String> = snapshot(context).records.filterValues(test).keys

    /** Where Game Bridge moved the folder at `path`, or null if it never did. */
    fun movedTo(
        context: Context,
        path: String,
    ): String? = snapshot(context).moved[path]

    /** A game folder moved: remembers the new place (for older icons) and carries its record along. */
    fun move(
        context: Context,
        from: File,
        to: File,
    ) {
        synchronized(lock) {
            val current = snapshot(context)
            val records = current.records.toMutableMap()
            val moved = current.moved.toMutableMap()
            moved[from.path] = to.path
            val oldKeys =
                setOf(folderKey(from), folderKey(File(runCatching { from.canonicalPath }.getOrDefault(from.path))))
            val carried = oldKeys.mapNotNull { records.remove(it) }.firstOrNull()
            if (carried != null) put(records, folderKey(to), carried)
            save(context, records, moved, current.flags)
        }
    }

    /** Whether a one-time step named `name` has been done. */
    fun flag(
        context: Context,
        name: String,
    ) = name in snapshot(context).flags

    fun setFlag(
        context: Context,
        name: String,
    ) {
        synchronized(lock) {
            val current = snapshot(context)
            save(context, current.records, current.moved, current.flags + name)
        }
    }

    private fun file(context: Context) = AtomicFile(File(context.filesDir, FILE))

    private fun put(
        records: MutableMap<String, Record>,
        key: String,
        record: Record,
    ) {
        if (record == Record()) records.remove(key) else records[key] = record
    }

    /** The file as it is now: from memory unless it changed on disk; filled from the old preferences the first time. */
    private fun snapshot(context: Context): Snapshot =
        synchronized(lock) {
            val atomic = file(context)
            val modified = atomic.baseFile.lastModified()
            cache?.takeIf { modified != 0L && it.modified == modified }?.let { return it }
            // AtomicFile keeps a .bak copy while it writes; either one means the file exists.
            if (!atomic.baseFile.exists() && !File(atomic.baseFile.path + ".bak").exists()) {
                val old = OldGamePreferences.read(context)
                save(context, old.records, old.moved, old.flags)
                return cache!!
            }
            // A damaged file (unlikely: writes are atomic) falls back to the old preferences, not to nothing.
            runCatching { read(atomic) }
                .getOrElse {
                    val old = OldGamePreferences.read(context)
                    Snapshot(old.records, old.moved, old.flags, 0L)
                }.also { cache = it }
        }

    private fun read(atomic: AtomicFile): Snapshot {
        val json = JSONObject(String(atomic.readFully(), Charsets.UTF_8))
        val records = HashMap<String, Record>()
        json.optJSONObject("records")?.let { all ->
            for (key in all.keys()) records[key] = recordOf(all.getJSONObject(key))
        }
        val moved = HashMap<String, String>()
        json.optJSONObject("moved")?.let { all -> for (key in all.keys()) moved[key] = all.getString(key) }
        val flags = HashSet<String>()
        json.optJSONArray("flags")?.let { all -> for (i in 0 until all.length()) flags += all.getString(i) }
        return Snapshot(records, moved, flags, atomic.baseFile.lastModified())
    }

    private fun save(
        context: Context,
        records: Map<String, Record>,
        moved: Map<String, String>,
        flags: Set<String>,
    ) {
        val json =
            JSONObject()
                .put("version", VERSION)
                .put("records", JSONObject().apply { for ((key, record) in records) put(key, jsonOf(record)) })
                .put("moved", JSONObject(moved))
                .put("flags", JSONArray(flags.sorted()))
        val atomic = file(context)
        val stream = atomic.startWrite()
        try {
            stream.write(json.toString(1).toByteArray(Charsets.UTF_8))
            atomic.finishWrite(stream)
        } catch (failure: Exception) {
            atomic.failWrite(stream)
            throw failure
        }
        cache = Snapshot(records.toMap(), moved.toMap(), flags.toSet(), atomic.baseFile.lastModified())
    }

    private fun recordOf(json: JSONObject) =
        Record(
            fingerprint = json.optString("fingerprint").takeIf { it.isNotEmpty() },
            hidden = json.optBoolean("hidden"),
            name = json.optString("name").takeIf { it.isNotEmpty() },
            appDeclined = json.optBoolean("appDeclined"),
            offlineAutoSwitched = json.optBoolean("offlineAutoSwitched"),
            offlineKeepRecording = json.optBoolean("offlineKeepRecording"),
        )

    /** Only the facts that are set, so the file stays short and readable. */
    private fun jsonOf(record: Record) =
        JSONObject().apply {
            record.fingerprint?.let { put("fingerprint", it) }
            if (record.hidden) put("hidden", true)
            record.name?.let { put("name", it) }
            if (record.appDeclined) put("appDeclined", true)
            if (record.offlineAutoSwitched) put("offlineAutoSwitched", true)
            if (record.offlineKeepRecording) put("offlineKeepRecording", true)
        }
}
