// The six per-game preference files Game Bridge used before GameRecords, read once to fill game-records.json.
// Used only by GameRecords.kt, the first time it finds no game-records.json. Uses Android's SharedPreferences.
// Main parts: Contents (what was found) and read (each old file turned into records, moved folders and flags).

package dev.braxten.gamebridge

import android.content.Context
import java.io.File

/**
 * Reads hidden_games, offline_auto_switch, iphone-apps, iphone-names, trusted-games and moved-folders.
 *
 * They are left on the phone unchanged (nothing reads them any more), so going back to an older
 * Game Bridge still finds them as they were when this one first started.
 */
internal object OldGamePreferences {
    class Contents(
        val records: Map<String, GameRecords.Record>,
        val moved: Map<String, String>,
        val flags: Set<String>,
    )

    fun read(context: Context): Contents {
        val records = HashMap<String, GameRecords.Record>()

        fun change(
            key: String,
            edit: (GameRecords.Record) -> GameRecords.Record,
        ) {
            records[key] = edit(records[key] ?: GameRecords.Record())
        }

        fun all(name: String) = context.getSharedPreferences(name, Context.MODE_PRIVATE).all

        fun set(
            name: String,
            key: String,
        ) = context
            .getSharedPreferences(name, Context.MODE_PRIVATE)
            .getStringSet(key, emptySet())
            .orEmpty()

        // Card facts, by Game.stateKey.
        for (key in set("hidden_games", "hidden_state_keys")) change(key) { it.copy(hidden = true) }
        for (key in set("offline_auto_switch", "auto_switched_games")) {
            change(key) { it.copy(offlineAutoSwitched = true) }
        }
        for (key in set("offline_auto_switch", "keep_recording_games")) {
            change(key) { it.copy(offlineKeepRecording = true) }
        }
        // Games' own apps the user said no to, by package name; custom names, by bundle id.
        for (app in set("iphone-apps", "declined")) change(GameRecords.appKey(app)) { it.copy(appDeclined = true) }
        for ((id, name) in all("iphone-names")) {
            val text = (name as? String)?.trim()?.takeIf { it.isNotEmpty() } ?: continue
            change(GameRecords.idKey(id)) { it.copy(name = text) }
        }
        // Trusted iPhone game folders, by path, and the one-time "games set up before" step.
        val flags = HashSet<String>()
        for ((path, fingerprint) in all("trusted-games")) {
            when {
                path == ":existing-added" -> {
                    flags += TrustedGames.EXISTING_ADDED
                }

                fingerprint is String -> {
                    change(GameRecords.folderKey(File(path))) {
                        it.copy(fingerprint = fingerprint)
                    }
                }
            }
        }
        val moved = all("moved-folders").mapNotNull { (from, to) -> (to as? String)?.let { from to it } }.toMap()
        return Contents(records, moved, flags)
    }
}
