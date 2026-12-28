// Resets an iPhone game's progress, and undoes the reset.
//
// Used by the Reset dialog (GameDialogs.kt, GameCards.kt) and by android/tools/ResetCheck.kt on the PC.
// Uses plain files only (no Context), so it can be checked on a computer.
//
// What the app shared with its extensions or its maker's other apps (ios/src/apple/shared/shared_folder.rs) moves
// with the saves, unless another app uses it too. BackupWriter.kt asks here what that is.
//
// Main parts: reset (moves the saves aside), undo (puts them back), canUndo, and shared (an app's shared folders).

package dev.braxten.gamebridge

import java.io.File

/**
 * Resetting an iPhone game's progress (its card's "Reset progress"): its home folder
 * (<root>/ios/<name>, where its saves are) moves to <root>/ios-reset/<name> as the one undo copy,
 * so the game starts fresh; "Undo reset" puts that copy back. The game must be closed first.
 * Plain files only (no Context), so tools/check-resets.sh can check it on the PC.
 */
object GameResets {
    private fun home(
        root: File,
        name: String,
    ) = File(File(root, "ios"), name)

    private fun undoCopy(
        root: File,
        name: String,
    ) = File(File(root, "ios-reset"), name)

    private fun safe(name: String) = name.isNotEmpty() && '/' !in name && name != "." && name != ".."

    /** A reset of this game can be undone. */
    fun canUndo(
        root: File,
        name: String,
    ): Boolean = safe(name) && undoCopy(root, name).isDirectory

    /** Moves the game's saves aside, replacing an older undo copy; null when done, else why not. */
    fun reset(
        root: File,
        name: String,
    ): String? {
        if (!safe(name)) return "That game's folder name can't be used."
        val home = home(root, name)
        if (!home.isDirectory || home.list().isNullOrEmpty()) return "There is no progress to reset."
        val copy = undoCopy(root, name)
        if (copy.exists() && !copy.deleteRecursively()) return "The older undo copy couldn't be removed."
        copy.parentFile!!.mkdirs()
        takeShared(root, name)
        if (!home.renameTo(copy)) return "The saves couldn't be moved aside."
        return null
    }

    /** The shared folders and files the app used, as paths under ios-shared: "scope/kind/name". */
    fun shared(home: File): List<String> =
        runCatching { File(home, "Library/gamebridge-shared.txt").readLines() }
            .getOrDefault(emptyList())
            .filter { line ->
                val parts = line.split('/')
                parts.size == 3 && parts.all(::safe)
            }

    /**
     * Moves what only this app used of the shared folders into its home, where the app puts it back at its next
     * use of it, so that a reset takes it along and undoing the reset brings it back.
     */
    private fun takeShared(
        root: File,
        name: String,
    ) {
        val home = home(root, name)
        val others = File(root, "ios").listFiles().orEmpty().filter { it.name != name }
        val kept = others.flatMap(::shared).toSet()
        for (line in shared(home).filter { it !in kept }) {
            val from = File(File(root, "ios-shared"), line)
            val to = File(home, "Library/gamebridge-shared/$line")
            if (from.exists() && to.parentFile!!.let { it.isDirectory || it.mkdirs() }) from.renameTo(to)
        }
    }

    /** Puts the saves from before the last reset back (the ones made since go); null when done, else why not. */
    fun undo(
        root: File,
        name: String,
    ): String? {
        if (!canUndo(root, name)) return "There is no reset to undo."
        val home = home(root, name)
        val copy = undoCopy(root, name)
        // The saves made since the reset go aside first, so a failed move leaves them in place.
        val since = File(home.parentFile, "$name.since-reset")
        since.deleteRecursively()
        if (home.exists() && !home.renameTo(since)) return "The current saves couldn't be moved."
        if (!copy.renameTo(home)) {
            since.renameTo(home)
            return "The saves couldn't be put back."
        }
        since.deleteRecursively()
        return null
    }
}
