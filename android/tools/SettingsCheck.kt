// Desktop check for GameSettings, run by android/tools/check-settings.sh.
// Verifies per-game default switches, saving choices to disk across restarts,
// and rejecting unsafe game identifiers that try to leave the folder.
// Main parts: assertion helper and settings round-trip checks in main().

import dev.braxten.gamebridge.GameSettings
import java.io.File

fun requireCheck(
    condition: Boolean,
    message: String,
) {
    if (!condition) throw AssertionError(message)
}

fun main() {
    val root =
        File(System.getProperty("java.io.tmpdir"), "settings-check-" + System.nanoTime()).apply {
            mkdirs()
        }
    try {
        val spellcraft = "com.appyentertainment.spellcraft"
        val keys = GameSettings.settings.map { it.key }
        requireCheck(keys.isNotEmpty(), "there are settings")
        requireCheck(
            GameSettings.settings.none { "IOS_PHONE_ANIM" in it.env },
            "phone animations are always on, not a setting",
        )
        requireCheck(
            GameSettings.choices(root, spellcraft).values.all { it },
            "SpellCraft starts with its switches on: ${GameSettings.choices(root, spellcraft)}",
        )
        requireCheck(
            GameSettings.env(root, spellcraft).split(';').containsAll(
                listOf("IOS_ANIM_LEAD=1", "IOS_ANIM_LEAD_EXTRA_MS=8"),
            ),
            "SpellCraft's switches: ${GameSettings.env(root, spellcraft)}",
        )
        requireCheck(
            GameSettings.choices(root, "com.other.game").values.none { it } &&
                GameSettings.env(root, "com.other.game") == "",
            "another game keeps the bridge's own behaviour",
        )

        GameSettings.set(root, spellcraft, keys.first(), false)
        GameSettings.set(root, "com.other.game", keys.first(), true)
        // A new read from the file, as after a restart.
        requireCheck(GameSettings.choices(root, spellcraft)[keys.first()] == false, "a switch turned off stays off")
        requireCheck(
            GameSettings.settings.first().env.split(';').none {
                it in GameSettings.env(root, spellcraft).split(';')
            },
            "and the game no longer gets it: ${GameSettings.env(root, spellcraft)}",
        )
        requireCheck(
            GameSettings.choices(root, "com.other.game")[keys.first()] == true,
            "a switch turned on stays on",
        )
        requireCheck(
            GameSettings
                .choices(root, spellcraft)
                .filterKeys { it != keys.first() }
                .values
                .all { it },
            "the others keep their defaults",
        )
        requireCheck(
            GameSettings.env(root, "../escape") == "" && !File(root.parentFile, "escape").exists(),
            "an odd identifier can't leave the folder",
        )
    } finally {
        root.deleteRecursively()
    }
    println("settings check: ok")
}
