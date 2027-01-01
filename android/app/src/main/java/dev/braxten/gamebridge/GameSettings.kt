// The on/off settings of an iPhone game, saved in a file and passed to the game when it starts.
// Used by the game's settings panel (GameSettingsPanel.kt), IosGameActivity.kt, and android/tools/SettingsCheck.kt on the PC.
// Uses plain files only (no Context), so it can be checked on a computer.
// Main parts: Setting (one switch), the list of settings, choices and set (what is on), and env (the game's switches).

package dev.braxten.gamebridge

import java.io.File

/**
 * An iPhone game's on/off settings (its card's Settings).
 *
 * Each starts at the game's own default, and a choice is kept in a file under the app's files
 * so it outlasts a restart.
 *
 * The game gets the iPhone layer's switches of the settings that are on when it starts
 * (IosGameActivity; setprop debug.gamebridge.ios.env still wins, for tests). Animations on
 * the phone are always on (the iPhone layer's default), so they aren't a setting.
 */
object GameSettings {
    /**
     * A setting: its key in the file, what the panel shows, and the switches it turns on.
     *
     * It starts on for the games in `onFor`. With `onlyThere` the other games don't have it at all.
     */
    class Setting(
        val key: String,
        val title: String,
        val description: String,
        val env: String,
        val onFor: Set<String>,
        val onlyThere: Boolean = false,
    )

    private const val SPELLCRAFT = "com.appyentertainment.spellcraft"
    private const val INFINITY_BLADE_3 = "com.chairentertainment.IB3"

    val settings =
        listOf(
            Setting(
                "anim_lead",
                "Animation timing lead",
                "The game's animation clock runs a little ahead, to the moment its frame reaches the screen.",
                "IOS_ANIM_LEAD=1;IOS_ANIM_LEAD_EXTRA_MS=8",
                setOf(SPELLCRAFT),
            ),
            // Opening a menu, the game puts scenery pictures away in a list its own memory clean-up can't see,
            // and crashes on closing the menu if one was cleaned up meanwhile. With no kinds allowed, none go away.
            Setting(
                "menu_crash_fix",
                "Menu crash fix",
                "Stops a crash that can happen when you close a menu.",
                "IOS_UNREAL_COMMAND=Set SwordEngine UnloadableTextureGroups ()",
                setOf(INFINITY_BLADE_3),
                onlyThere = true,
            ),
        )

    /** The settings the game has. */
    fun settingsFor(id: String): List<Setting> = settings.filter { !it.onlyThere || id in it.onFor }

    /** The file of the game with CFBundleIdentifier `id`; null for an id that isn't a plain name. */
    internal fun file(
        root: File,
        id: String,
        folder: String = "game-settings",
    ): File? =
        if (id.isEmpty() || id == "." || id == ".." || id.any { !it.isLetterOrDigit() && it !in "._-" }) {
            null
        } else {
            File(File(root, folder), id)
        }

    private fun saved(
        root: File,
        id: String,
    ): Map<String, Boolean> =
        file(root, id)
            ?.takeIf { it.isFile }
            ?.readLines()
            .orEmpty()
            .mapNotNull { it.split('=', limit = 2).takeIf { pair -> pair.size == 2 } }
            .associate { (key, value) -> key.trim() to (value.trim() == "1") }

    /** Each setting's key and whether it's on for the game. */
    fun choices(
        root: File,
        id: String,
    ): Map<String, Boolean> {
        val saved = saved(root, id)
        return settingsFor(id).associate { it.key to (saved[it.key] ?: (id in it.onFor)) }
    }

    /** Turns a setting on or off for the game. */
    fun set(
        root: File,
        id: String,
        key: String,
        on: Boolean,
    ) {
        val file = file(root, id) ?: return
        val saved = saved(root, id) + (key to on)
        file.parentFile?.mkdirs()
        file.writeText(saved.entries.joinToString("") { "${it.key}=${if (it.value) 1 else 0}\n" })
    }

    /** The switches the game starts with ("NAME=VALUE;..."; empty for none). */
    fun env(
        root: File,
        id: String,
    ): String {
        val on = choices(root, id)
        return settingsFor(id).filter { on[it.key] == true }.joinToString(";") { it.env }
    }
}
