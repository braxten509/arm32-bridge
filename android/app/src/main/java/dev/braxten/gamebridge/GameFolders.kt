// Where game files live on the phone and how Game Bridge moves them into its own folders.
// Used by Games.scan in Games.kt and the Move buttons in GameDialogs.kt. Uses the phone's storage folders.
// Main parts: storageRoots and files (finding files), folderFor and inPlace (where a game belongs), move and moveBack.

package dev.braxten.gamebridge

import android.content.Context
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.drawable.AdaptiveIconDrawable
import android.graphics.drawable.Drawable
import android.os.Environment
import android.os.storage.StorageManager
import dev.braxten.gamebridge.Games.KnownData
import dev.braxten.gamebridge.Games.Seen
import dev.braxten.gamebridge.Games.Unsure
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.zip.ZipFile

/** The phone's own storage ("Phone"), then each SD card or USB drive. */
internal fun Games.storageRoots(context: Context): List<Pair<File, String>> {
    val phone = Environment.getExternalStorageDirectory()
    val others =
        context
            .getSystemService(StorageManager::class.java)
            .storageVolumes
            .mapNotNull { volume ->
                volume.directory?.takeIf { it != phone }?.let {
                    it to
                        (volume.getDescription(context) ?: it.name)
                }
            }
    return listOf(phone to "Phone") + others
}

/** Game files (APKs, bundles), loose game data files (.obb) and .zip files (which may hold one). */
internal fun Games.files(folder: File): List<File> {
    val entries = folder.listFiles() ?: return emptyList()
    return entries.flatMap { entry ->
        when {
            entry.name.startsWith('.') -> {
                emptyList()
            }

            // An unpacked iPhone game: the folder is the game.
            entry.isDirectory &&
                entry.name.endsWith(
                    ".app",
                    ignoreCase = true,
                ) && File(entry, "Info.plist").isFile -> {
                listOf(entry)
            }

            entry.isDirectory -> {
                if ((entry.name in skipped && isRoot(folder)) ||
                    isOriginals(entry)
                ) {
                    emptyList()
                } else {
                    files(entry)
                }
            }

            entry.name.endsWith(".apk", ignoreCase = true) || isBundle(entry) || isIpa(entry) -> {
                listOf(entry)
            }

            entry.name.endsWith(".obb", ignoreCase = true) || isZip(entry) -> {
                listOf(entry)
            }

            else -> {
                emptyList()
            }
        }
    }
}

/** Game Bridge/Originals holds spare copies the owner keeps: left out of the search for games ([scan] reads it on its own). */
internal fun Games.isOriginals(folder: File) =
    folder.name == ORIGINALS && folder.parentFile?.let { it.name == FOLDER && isRoot(it.parentFile ?: it) } == true

internal fun Games.isRoot(folder: File) =
    folder == Environment.getExternalStorageDirectory() ||
        folder.parentFile?.path == "/storage"

internal const val ANDROID = "Android"
internal const val IPHONE = "iPhone"
internal const val ORIGINALS = "Originals"

/** The top of the drive `file` is on (phone storage, an SD card), or null. */
internal fun Games.driveOf(file: File): File? =
    generateSequence(file.absoluteFile.parentFile) { it.parentFile }.firstOrNull(::isRoot)

internal fun Games.folderFor(
    file: File,
    kind: String,
) = driveOf(file)?.let { File(File(it, FOLDER), kind) }

/** `file` is somewhere in Game Bridge/`kind` (inside folders of the owner's own too). */
internal fun Games.inside(
    file: File,
    kind: String,
) = folderFor(file, kind)?.let { file.path.startsWith(it.path + "/") } == true

fun Games.isIpa(file: File) = file.isFile && file.name.endsWith(".ipa", ignoreCase = true)

internal fun Games.isIphoneApp(file: File) = file.isDirectory && file.name.endsWith(".app", ignoreCase = true)

internal fun Games.isIphone(file: File) = isIphoneApp(file) || isIpa(file)

/** A card's file is where it belongs. */
internal fun Games.inPlace(file: File) = inside(file, if (isIphone(file)) IPHONE else ANDROID)

/**
 * Each of the game's files that isn't in the Game Bridge folder yet, with the folder it goes to.
 * A file no longer there has moved (or gone), so a card stops asking as soon as it moves.
 * An .ipa isn't moved first: tapping Unpack puts its .app in Game Bridge/iPhone and moves the .ipa to Originals.
 */
internal fun Games.moves(game: Game): List<Pair<File, File>> {
    if (game.action == Action.UnpackIphone) return emptyList()
    return buildList {
        fun add(
            file: File,
            kind: String,
        ) {
            if (!inside(file, kind) && file.exists()) folderFor(file, kind)?.let { add(file to it) }
        }
        game.file?.let { add(it, if (isIphone(it)) IPHONE else ANDROID) }
        game.looseData?.let { add(it.file, ANDROID) }
        game.copies.forEach { add(it, ORIGINALS) }
        // Spare data files anywhere in the Game Bridge folder stay put.
        game.otherData.filter { !inside(it, ANDROID) }.forEach { add(it, ORIGINALS) }
    }
}

/** The card shows Move instead of its other buttons until this is false. */
fun Games.needsMove(game: Game) = moves(game).isNotEmpty()

/**
 * Moves the game's files into the Game Bridge folder; a problem to show, or null. Each file keeps
 * its name (a game data file is found by its name, an iPhone game's saves go by its folder's), so
 * a name already taken there goes in a numbered folder inside it ("2", "3", …).
 */
fun Games.move(
    context: Context,
    game: Game,
): String? = move(context, moves(game))

/** The card's file alone, with the folder of `kind` on its drive it goes to. */
internal fun Games.alone(
    game: Game,
    kind: (File) -> String,
): List<Pair<File, File>> =
    listOfNotNull(
        game.file?.takeIf { it.exists() }?.let { file ->
            folderFor(file, kind(file))?.let { file to it }
        },
    )

/** Moves the card's file (only it, not its data file or copies) into Game Bridge/Originals, as a spare copy. */
fun Games.moveToOriginals(
    context: Context,
    game: Game,
): String? = move(context, alone(game) { ORIGINALS })

/** Moves a spare copy out of Game Bridge/Originals to Game Bridge/Android or /iPhone, where it is a game's card again. */
fun Games.moveBack(
    context: Context,
    game: Game,
): String? = move(context, alone(game) { if (isIphone(it)) IPHONE else ANDROID })

/** Free path for `name` inside `folder`, using numbered subfolders ("2", "3", …) if taken. */
internal fun Games.nextFreeSlot(
    folder: File,
    name: String,
): File =
    generateSequence(1) { it + 1 }
        .map {
            File(
                if (it ==
                    1
                ) {
                    folder
                } else {
                    File(folder, "$it")
                },
                name,
            )
        }.first { !it.exists() }

/** Transfers a cached `seen` entry when a file moves without changing content. */
internal fun Games.moveSeen(
    context: Context,
    from: File,
    to: File,
) {
    seen.remove(from.path)?.let { entry ->
        val place =
            storageRoots(context)
                .firstOrNull { (root, _) -> to.path.startsWith(root.path + "/") }
                ?.let { (root, name) -> place(root, name, to) } ?: entry.game?.place.orEmpty()
        seen[to.path] = Seen(entry.length, entry.modified, entry.game?.copy(file = to, place = place))
    }
}

/** Moves each file into its folder, with the rules above. */
internal fun Games.move(
    context: Context,
    moves: List<Pair<File, File>>,
): String? {
    val problems = mutableListOf<String>()
    for ((file, folder) in moves) {
        // Moved already (a data file two versions share).
        if (!file.exists()) continue
        val target = nextFreeSlot(folder, file.name)
        target.parentFile!!.mkdirs()
        if (!file.renameTo(target)) {
            problems +=
                "${file.name} couldn't be moved to ${target.parentFile!!.relativeTo(driveOf(target)!!).path}."
            continue
        }
        if (isIphoneApp(target)) remember(context, file, target)
        // What was read about it still holds (moving keeps its size and date), so it isn't read again.
        moveSeen(context, file, target)
    }
    return problems.firstOrNull()
}

internal const val MOVED = "moved-folders"

/** An iPhone game's old folder → its new one, for home-screen apps and shortcuts that still have the old one. */
internal fun Games.remember(
    context: Context,
    from: File,
    to: File,
) {
    context
        .getSharedPreferences(MOVED, Context.MODE_PRIVATE)
        .edit()
        .putString(from.path, to.path)
        .commit()
    TrustedGames.move(context, from, to)
}

/** Where an iPhone game folder is now: `folder` itself, or where Game Bridge moved it. */
fun Games.current(
    context: Context,
    folder: File,
): File {
    val moved = context.getSharedPreferences(MOVED, Context.MODE_PRIVATE)
    // Moved more than once: follow each step (a few at most, so a loop of entries can't hang).
    return generateSequence(folder) { from ->
        if (File(from, "Info.plist").isFile) {
            null
        } else {
            (moved.getString(from.path, null) ?: moved.getString(from.canonicalPath, null))?.let(::File)
        }
    }.take(8)
        .last()
}

/** Where iPhone games go on the phone's own storage. */
fun Games.iphoneFolder() = File(File(Environment.getExternalStorageDirectory(), FOLDER), IPHONE)

/** Where Android games go on the phone's own storage. */
fun Games.androidFolder() = File(File(Environment.getExternalStorageDirectory(), FOLDER), ANDROID)

/** "Download", "Documents/Games", or the drive's name for files on an SD card. */
internal fun Games.place(
    root: File,
    rootName: String,
    file: File,
): String {
    val folder = file.parentFile!!.relativeTo(root).path
    return when {
        rootName == "Phone" && folder.isEmpty() -> "Phone storage"
        rootName == "Phone" -> folder
        folder.isEmpty() -> rootName
        else -> "$rootName/$folder"
    }
}
