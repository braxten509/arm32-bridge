// Desktop check for GameResets, run by android/tools/check-resets.sh.
// Verifies that resetting an iPhone game's saves keeps one undo copy,
// restores it cleanly on undo, and refuses unsafe or empty resets.
// Main parts: assertion helper and end-to-end reset/undo checks in main().

import dev.braxten.gamebridge.GameResets
import java.io.File
import java.nio.file.Files

fun requireCheck(
    condition: Boolean,
    message: String,
) {
    if (!condition) throw AssertionError(message)
}

fun main() {
    val root = Files.createTempDirectory("resets").toFile()
    try {
        val save =
            File(root, "ios/Game/Documents/save.dat").apply {
                parentFile.mkdirs()
                writeText("level 9")
            }
        File(root, "ios/Other/Documents/save.dat").apply {
            parentFile.mkdirs()
            writeText("other")
        }
        requireCheck(!GameResets.canUndo(root, "Game"), "nothing to undo before a reset")

        requireCheck(GameResets.reset(root, "Game") == null, "reset works")
        requireCheck(!save.exists(), "the saves are gone from the game")
        requireCheck(GameResets.canUndo(root, "Game"), "a reset can be undone")
        requireCheck(File(root, "ios/Other/Documents/save.dat").readText() == "other", "other games keep their saves")

        // Played again after the reset, then reset a second time: the newer saves are the undo copy.
        save.apply {
            parentFile.mkdirs()
            writeText("level 1")
        }
        requireCheck(GameResets.reset(root, "Game") == null, "second reset works")
        requireCheck(GameResets.undo(root, "Game") == null, "undo works")
        val restored = save.takeIf { it.exists() }?.readText()
        requireCheck(save.readText() == "level 1", "undo restores saves from before last reset: $restored")
        requireCheck(!GameResets.canUndo(root, "Game"), "only one undo")
        requireCheck(GameResets.undo(root, "Game") != null, "a second undo is refused")

        requireCheck(GameResets.reset(root, "Missing") != null, "a game with no saves has nothing to reset")
        requireCheck(
            GameResets.reset(root, "..") != null && GameResets.reset(root, "a/b") != null,
            "names that leave the folder are refused",
        )
        println("reset check: all good")
    } finally {
        root.deleteRecursively()
    }
}
